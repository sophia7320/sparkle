#!/usr/bin/env python3
"""Run official-full groups in parallel with isolated rootfs, images, logs and net ports."""

import argparse
import concurrent.futures
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

SUITE_SUFFIX = "_testcode.sh"


def parse_groups(text):
    return [item for item in re.split(r"[\s,]+", text.strip()) if item]


def discover_groups(release_img, suite, exclude):
    image = Path(release_img)
    if not image.exists() and Path(str(image) + ".xz").exists():
        subprocess.run(["xz", "-dk", str(image) + ".xz"], check=True)
    if not image.exists():
        raise SystemExit(f"missing release image: {release_img}")
    try:
        listing = subprocess.check_output(
            ["debugfs", "-R", f"ls -p /{suite}", str(image)],
            text=True,
            stderr=subprocess.DEVNULL,
        )
    except (OSError, subprocess.CalledProcessError) as exc:
        raise SystemExit(f"failed to list groups from {release_img}: {exc}")

    excluded = set(exclude)
    groups = []
    for line in listing.splitlines():
        parts = line.split("/")
        if len(parts) < 6 or not parts[2].startswith("100"):
            continue
        name = parts[5]
        if not name.endswith(SUITE_SUFFIX):
            continue
        group = name[: -len(SUITE_SUFFIX)]
        if group and group not in excluded:
            groups.append(group)
    return sorted(dict.fromkeys(groups))


def clean_make_env():
    env = os.environ.copy()
    for key in ("MAKEFLAGS", "MFLAGS", "MAKELEVEL"):
        env.pop(key, None)
    return env


def make_network_args(arch, port):
    device = "virtio-net-device" if arch == "riscv64" else "virtio-net-pci"
    return (
        f"-device {device},netdev=net0 -netdev user,id=net0,"
        f"hostfwd=tcp::{port}-:5555,hostfwd=udp::{port}-:5555"
    )


def run_group(args, group, index, base_dir):
    safe = re.sub(r"[^A-Za-z0-9_.-]", "_", group)
    work = base_dir / safe
    work.mkdir(parents=True, exist_ok=True)
    root = work / "root"
    image = work / "image.img"
    log = work / "log"
    status_path = Path(str(log) + ".status")
    make_log = work / "make.log"

    shutil.rmtree(root, ignore_errors=True)
    for path in (image, log, status_path):
        try:
            path.unlink()
        except FileNotFoundError:
            pass

    port = args.port_base + index
    net = make_network_args(args.arch, port)
    cmd = [
        "make",
        "-s",
        "--no-print-directory",
        f"ARCH={args.arch}",
        f"GROUP={group}",
        f"OFFICIAL_GROUP={group}",
        f"OFFICIAL_SUITE={args.suite}",
        f"OFFICIAL_FULL_ROOT={root}",
        f"OFFICIAL_FULL_IMG={image}",
        f"OFFICIAL_FULL_LOG={log}",
        f"OFFICIAL_FULL_TIMEOUT={args.timeout}",
        f"OFFICIAL_NET={net}",
        "official-full-image",
        "official-full-run",
    ]
    started = time.monotonic()
    with make_log.open("w", encoding="utf-8", errors="replace") as out:
        proc = subprocess.run(
            cmd,
            cwd=args.repo,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=subprocess.STDOUT,
            env=clean_make_env(),
        )
    elapsed = time.monotonic() - started
    timed_out = False
    if log.exists():
        try:
            timed_out = "terminating on signal 15" in log.read_text(
                encoding="utf-8", errors="replace"
            )
        except OSError:
            pass
    return {
        "group": group,
        "returncode": proc.returncode,
        "elapsed": elapsed,
        "log": log,
        "make_log": make_log,
        "timed_out": timed_out,
        "port": port,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch", default=os.environ.get("OFFICIAL_ARCH", "riscv64"))
    parser.add_argument("--jobs", "-j", type=int, default=int(os.environ.get("JOBS", "4")))
    parser.add_argument("--timeout", type=int, default=int(os.environ.get("OFFICIAL_FULL_TIMEOUT", "300")))
    parser.add_argument("--suite", default=os.environ.get("OFFICIAL_SUITE", "glibc"))
    parser.add_argument("--groups", default=os.environ.get("OFFICIAL_GROUP", ""))
    parser.add_argument("--exclude", default=os.environ.get("OFFICIAL_FULL_EXCLUDE", "ltp"))
    parser.add_argument("--release-img", default=os.environ.get("OFFICIAL_RELEASE_IMG", ""))
    parser.add_argument("--port-base", type=int, default=int(os.environ.get("OFFICIAL_FULL_PORT_BASE", "5600")))
    parser.add_argument("--base-dir", default="")
    parser.add_argument("--skip-build", action="store_true")
    args = parser.parse_args(argv)

    if args.jobs < 1:
        raise SystemExit("--jobs must be >= 1")
    if args.arch not in ("riscv64", "loongarch64"):
        raise SystemExit("--arch must be riscv64 or loongarch64")

    args.repo = Path.cwd()
    base_dir = Path(args.base_dir) if args.base_dir else args.repo / f"target/official-full-parallel-{args.arch}"
    base_dir.mkdir(parents=True, exist_ok=True)

    groups = parse_groups(args.groups)
    if not groups:
        if not args.release_img:
            raise SystemExit("--release-img is required when --groups is empty")
        groups = discover_groups(args.release_img, args.suite, parse_groups(args.exclude))
    if not groups:
        raise SystemExit("no test groups found")

    if not args.skip_build:
        build_log = base_dir / "make-all.log"
        print(f"[build] make all (log: {build_log})", flush=True)
        with build_log.open("w", encoding="utf-8", errors="replace") as out:
            proc = subprocess.run(
                ["make", "all"],
                cwd=args.repo,
                stdin=subprocess.DEVNULL,
                stdout=out,
                stderr=subprocess.STDOUT,
                env=clean_make_env(),
            )
        if proc.returncode != 0:
            print(f"build failed (see {build_log})", file=sys.stderr)
            return proc.returncode

    print(
        f"[parallel] arch={args.arch} groups={len(groups)} jobs={args.jobs} "
        f"timeout={args.timeout}s base={base_dir}",
        flush=True,
    )
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        future_map = {
            pool.submit(run_group, args, group, index, base_dir): group
            for index, group in enumerate(groups)
        }
        for future in concurrent.futures.as_completed(future_map):
            group = future_map[future]
            try:
                result = future.result()
            except Exception as exc:  # keep other groups running
                result = {
                    "group": group,
                    "returncode": 1,
                    "elapsed": 0.0,
                    "log": base_dir / group / "log",
                    "make_log": base_dir / group / "make.log",
                    "timed_out": False,
                    "error": str(exc),
                }
            results.append(result)
            state = "PASS" if result["returncode"] == 0 else "FAIL"
            extra = " timeout" if result.get("timed_out") else ""
            print(
                f"[{state}] {group} {result['elapsed']:.1f}s port={result['port']} "
                f"log={result['log']}{extra}",
                flush=True,
            )

    print("\nsummary:")
    failed = 0
    for result in sorted(results, key=lambda item: item["group"]):
        state = "PASS" if result["returncode"] == 0 else "FAIL"
        failed += result["returncode"] != 0
        print(
            f"  {state:4} {result['group']:12} {result['elapsed']:7.1f}s "
            f"rc={result['returncode']} log={result['log']}"
        )
    print(f"failed: {failed}/{len(results)}; logs under {base_dir}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
