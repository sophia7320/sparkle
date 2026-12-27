# 构建与运行

## 工具链与依赖

- 仓库根 `rust-toolchain.toml` 固定 `nightly-2025-01-18`（rustc 1.86）以及 `riscv64gc-unknown-none-elf`、`loongarch64-unknown-none` 两个 target。
- 内核代码必须与该工具链兼容，不依赖 nightly 专属特性；构建配置通过 Cargo 环境变量注入。
- `kernel/build.rs` 在构建时把 `tests/user/init.c` 与 `tests/user/init_start.S` 编译为 freestanding `/init` 并嵌入内核。默认交叉编译器为 riscv64 的 `riscv64-linux-gnu-gcc`、loongarch64 的 `loongarch64-linux-gnu-gcc`（缺失时尝试 `loongarch64-linux-musl-gcc`）；可通过 `SPARKLE_INIT_CC` 覆盖。构建阶段找不到可用交叉编译器时 `kernel/build.rs` 会失败。
- 用户态冒烟程序默认使用 `USER_CC=riscv64-linux-gnu-gcc` 与 `USER_CC_la`（自动探测 `loongarch64-linux-gnu-gcc` 或 `loongarch64-linux-musl-gcc`）；`basic-rv-build`/`basic-la-build` 使用 `TESTSUITE_REPO/basic/user` 下的测试源码与交叉编译器生成测例。
- 调试使用 `GDB ?= gdb-multiarch`、`GDB_PORT ?= 1234`，QEMU 默认 `QEMU_riscv64 ?= qemu-system-riscv64`、`QEMU_loongarch64 ?= qemu-system-loongarch64`。
- `rust-analyzer` 本体独立使用 stable 工具链中的二进制；Neovim/rustaceanvim 直接指向该二进制，不使用 `rustup run stable rust-analyzer`，以保持子进程 `cargo`/`rustc` 遵循项目 pin。不在 `rust-toolchain.toml` 中添加 `rust-analyzer` 等可选组件。
- 官方镜像准备与校验还需要宿主机 `mkfs.ext4`、`debugfs`、`truncate`、`python3`（使用 release 镜像时镜像来源需要预先准备）。

## 构建期内存配置

以下 Makefile 变量会被导出为同名 `SPARKLE_*` 环境变量，由 `ostd/build.rs` 转成编译期环境变量，`ostd` 通过 `option_env!` 读取；直接使用 `cargo` 未设置时采用源码中的默认值（其中 `SPARKLE_FRAME_POOL_MB` 回退 `128`，其余为 `48`/`256`/`64`）。每次构建前修改这些值会改变编译期常量，需要相应重新编译。

| Makefile 变量 | 环境变量 | 默认值 | 作用 |
| --- | --- | --- | --- |
| `FRAME_POOL_MB` | `SPARKLE_FRAME_POOL_MB` | `256` | 物理页池大小（MiB），同时决定 `ram_range()` 大小与内容页帧锁表 `FRAME_LOCKS` 容量 |
| `HEAP_MB` | `SPARKLE_HEAP_MB` | `48` | 静态内核堆大小（MiB） |
| `FRAME_CACHE_PAGES` | `SPARKLE_FRAME_CACHE_PAGES` | `256` | 单页 `FrameTracker` 回收缓存页数 |
| `DMA_POOL_KB` | `SPARKLE_DMA_POOL_KB` | `64` | 静态 DMA 池大小（KiB） |

- 物理页池物理基址：riscv64 `0x84000000`，loongarch64 `0x04000000`。Makefile 默认 256 MiB 配置下，riscv64 覆盖 `0x84000000..0x94000000`；loongarch64 受 `0x10000000` MMIO 边界限制，实际覆盖 `0x04000000..0x10000000`（192 MiB）。未设置环境变量时 `ostd/build.rs`/源码回退为 128 MiB。
- `FRAME_LOCKS` 表项数量为 `FRAME_POOL_MB * 1024 * 1024 / 4096`（按配置值计算，与锁表容量一致）。

## Makefile 目标

| 目标 | 说明 |
| --- | --- |
| `make all` | 评测入口：构建并生成根目录下的 `kernel-rv` 与 `kernel-la`（ELF），不链接测试 |
| `make build` | 同 `all` |
| `make kernel-rv` | 构建 riscv64 内核并复制为 `kernel-rv` |
| `make kernel-la` | 构建 loongarch64 内核并复制为 `kernel-la` |
| `make vendor-restore` | 从非隐藏的 `vendor-hidden.tar` 恢复 `vendor/` 的被过滤元数据 |
| `make run-riscv64` | 在 QEMU `virt` 中运行 `kernel-rv`（`-bios default`） |
| `make run-loongarch64` | 在 QEMU 中运行 `kernel-la` |
| `make debug-riscv64` / `debug-loongarch64` | 以 `-S -gdb tcp::$(GDB_PORT)` 启动 QEMU 等待 GDB 连接，附加 `$(DEBUG_EXTRA)` |
| `make gdb-riscv64` / `gdb-loongarch64` | 用 `$(GDB)` 连接目标架构 release 内核 ELF 到 `:$(GDB_PORT)` |
| `make check-block`（`check-block-rv` / `check-block-la`） | 块设备正确性测试（默认开发测试层）：构建 `sparkle-test-kernel`，以空白 1 MiB 磁盘运行双架构测试，先执行页分配器自测与 frame-lock/COW 回归测试，断言 `page allocator: OK` 与 `block correctness: OK` |
| `make smoke-block`（`smoke-block-rv` / `smoke-block-la`） | 块设备 smoke 测试：以 16 MiB EXT4 镜像运行双架构测试，先执行页分配器自测与 frame-lock/COW 回归测试，断言 `page allocator: OK`、`ext4 mount: OK` 与 `ext4 read: OK` |
| `make user-smoke` | 构建 riscv64 正常内核与 EXT4 镜像，运行 U-mode `hello.S` 的 `write`/`getpid`/`exit`，断言 `user start` 与 `user write: OK` |
| `make user-smoke-la` | 同上，使用 loongarch64 内核与用户程序 |
| `make basic-rv-build` / `basic-la-build` | 从 `../testsuits-pre2025/basic/user` 构建 riscv64/loongarch64 的 basic 测试程序（生成 `target/basic-*/` 工作目录与 `../testsuits-pre2025/basic/user/build/<arch>`） |
| `make basic-smoke` | 依赖 `basic-rv-build`，用 riscv64 内核在 EXT4 测试镜像上运行 basic 测例，断言组起止标记、`getpid success.` 与 32 行 `Testing ` |
| `make official-image` | 准备 `official-test` 使用的测试镜像 `target/official-<arch>.img` 与包装脚本 |
| `make official-full-image` | 准备 `official-full` 使用的测试镜像 `target/official-full-<arch>.img` |
| `make official-test` | 依赖 `all` 与 `official-image`，以官方参数运行 `OFFICIAL_BASIC_GROUPS`（或 `OFFICIAL_GROUP`）组并校验输出 |
| `make official-full` | 依赖 `all`、`official-full-image` 与 `official-full-run`，release 模式生成镜像时排除 `OFFICIAL_FULL_EXCLUDE`，运行镜像中全部测试组并校验输出 |
| `make official-full-run` | 以官方参数运行已生成的 `OFFICIAL_FULL_IMG` 并校验日志（不重建镜像） |
| `make official-full-parallel` | 调用 `scripts/run_official_full_parallel.py`，按 `JOBS` 并行运行多个分组，每组拥有独立 root、镜像、日志与 hostfwd 端口 |
| `make clean` | 执行 `cargo clean`，删除 basic 构建工作目录与根目录 `kernel-rv`、`kernel-la` |

`check-block`/`smoke-block` 的 `-rv`/`-la` 子目标均构建 `sparkle-tests` 的 `sparkle-test-kernel` 并链接 `sparkle_kernel` 与 `sparkle_tests`。两者传入的 QEMU 参数为 `-m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off`：riscv64 使用 `-machine virt -bios default` 与 `virtio-blk-device,bus=virtio-mmio-bus.0`，loongarch64 使用 `-machine virt` 与 `virtio-blk-pci`。测试内核 `kernel_main` 依次运行 `run_page_allocator()`、`run_frame_lock_tests()`（输出 `frame lock: OK` 或具体失败原因；失败则 `exit(1)` 不再运行磁盘测试），再由 `run_disk_tests` 根据磁盘是否含 EXT4 超级块魔数自动选择 EXT4 smoke 或块设备正确性测试；测试内核不参与普通内核启动。`user-smoke`/`user-smoke-la`/`basic-smoke` 使用相同的 `-m 256M -smp 1 -no-reboot -icount shift=3,align=off,sleep=off` 基础参数。

可使用 `CARGO="cargo +nightly-2025-01-18" make all` 以评测工具链构建。所有构建目标均依赖 `vendor-restore`，并通过 `--config 'source.crates-io.replace-with="vendored-sources"'` 与 `--config 'source.vendored-sources.directory="<repo>/vendor"'` 使用仓库内 `vendor/` 离线构建。

## 调试

1. 终端一运行 `make debug-riscv64` 或 `make debug-loongarch64`：目标依赖对应的 `kernel-rv`/`kernel-la` 构建，启动 QEMU 并附加 `-S -gdb tcp::$(GDB_PORT)`（默认端口 1234），可用 `DEBUG_EXTRA` 追加 QEMU 参数，例如 `make debug-riscv64 GDB_PORT=1235 DEBUG_EXTRA="-s"`。
2. 终端二运行 `make gdb-riscv64` 或 `make gdb-loongarch64`：默认使用 `gdb-multiarch` 加载 `target/<target>/release/sparkle-kernel` 并执行 `-ex 'target remote :<GDB_PORT>'`。可通过 `GDB=...`、`GDB_PORT=...` 覆盖；两架构的内核 ELF target 分别为 `target/riscv64gc-unknown-none-elf/release/sparkle-kernel` 与 `target/loongarch64-unknown-none/release/sparkle-kernel`。

## 官方测试镜像

### 变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `ARCH` / `OFFICIAL_ARCH` | `riscv64` | 选择测试架构；影响 `OFFICIAL_KERNEL`、QEMU 程序、镜像与日志路径 |
| `OFFICIAL_SUITE` | `glibc` | release 镜像中提取的套件目录（`glibc` 或 `musl`） |
| `OFFICIAL_GROUP` / `GROUP` | 空 | 仅运行指定单个测试组；为空时使用 `OFFICIAL_BASIC_GROUPS` |
| `OFFICIAL_BASIC_GROUPS` | `basic busybox lua`（或 `OFFICIAL_GROUP`） | `official-test` 使用的组及 release 包装脚本生成的组 |
| `OFFICIAL_IMG_SOURCE` | 有 release 镜像/`.xz` 时为 `release`，否则 `rootfs` | 镜像来源模式 |
| `RELEASE_DIR` | `../release-pre-20250615` | release 镜像目录 |
| `OFFICIAL_RELEASE_IMG` | `$(RELEASE_DIR)/sdcard-rv.img` 或 `sdcard-la.img` | release 测试磁盘镜像；缺失且存在 `.xz` 时自动 `xz -dk` |
| `OFFICIAL_ROOT_SRC` | `../testsuits-pre2025/sdcard/<arch>`（存在时），否则 `testsuite/root`（la 为 `testsuite/root-loongarch64`） | rootfs 模式镜像源 |
| `OFFICIAL_FULL_SRC` | 同上（按 `OFFICIAL_ARCH` 选择） | `official-full-image` 的 rootfs 模式源 |
| `OFFICIAL_IMG_SIZE` | `128M` | 生成的测试镜像大小 |
| `OFFICIAL_FULL_EXCLUDE` | `ltp` | `official-full-image` 在 release 模式生成镜像时排除的组名列表；`official-full-parallel` 用于发现组 |
| `OFFICIAL_FULL_GROUP_TIMEOUTS` | 空 | 传给并行 runner 的 `GROUP=SECONDS` 列表（空白/逗号分隔）；`0` 关闭该组外部超时，未列出的组使用 `OFFICIAL_FULL_TIMEOUT` |
| `OFFICIAL_FULL_ROOT` / `OFFICIAL_FULL_IMG` | `target/official-full-<arch>-root` / `target/official-full-<arch>.img` | `official-full` 的 root 目录与测试镜像路径；并行 runner 为每组覆盖 |
| `JOBS` | `4` | `official-full-parallel` 的并行组数 |
| `OFFICIAL_FULL_PORT_BASE` | `5600` | 并行 runner 的 hostfwd 端口基址；第 `i` 组的 TCP/UDP host 端口均为 `PORT_BASE + i`，转发到 guest 5555 |
| `OFFICIAL_MEM` | `1G` | 官方 QEMU `-m` 参数 |
| `OFFICIAL_SMP` | `1` | 官方 QEMU `-smp` 参数 |
| `OFFICIAL_ICOUNT` | `shift=1,align=off,sleep=off` | 官方 QEMU `-icount` 参数 |
| `OFFICIAL_TIMEOUT` / `OFFICIAL_FULL_TIMEOUT` | `0` / `0` | `official-test` / `official-full`（含 `official-full-parallel` 每组）秒级外部超时；默认 `0` 关闭外部 timeout，由 guest 自然关机 |
| `OFFICIAL_LOG` / `OFFICIAL_FULL_LOG` | `target/official-<arch>.log` / `target/official-full-<arch>.log` | 运行日志；存在 basic 组时额外生成 `.json` 校验结果；并行 runner 为每组覆盖 |
| `OFFICIAL_TEST_RUNNER` | `../testsuits-pre2025/basic/user/src/oscomp/test_runner.py` | basic 组结果校验脚本 |
| `TESTSUITE_REPO` | `../testsuits-pre2025` | 本地 pre-2025 测试仓库路径 |

### 镜像准备

- release 模式（`OFFICIAL_IMG_SOURCE=release`）：从 `OFFICIAL_RELEASE_IMG` 提取所选套件的顶层文件、`OFFICIAL_BASIC_GROUPS` 包含 `basic` 时的 `basic/` 目录以及 `lib/` 到 `target/official-<arch>-root/`；当 `OFFICIAL_SUITE=musl` 时额外创建根 `glibc/` 并提取 release 镜像的 `/glibc/lib` 到 `glibc/lib`（供 musl 组中依赖 glibc 库的测例/工具使用）。通过符号链接提供 `/lib`、`/lib64`（指向套件 `lib`）、`/busybox`（指向套件 busybox）及 `/bin/{busybox,sh,sleep,ls}`；为每个 `OFFICIAL_BASIC_GROUPS` 组生成根目录 `<group>-<suite>_testcode.sh` 包装脚本（内容为 `cd /<suite>` 后执行 `./busybox sh ./<group>_testcode.sh`）；最后用 `mkfs.ext4 -d` 生成 `OFFICIAL_IMG_SIZE` 镜像。镜像缺失且存在 `.xz` 时目标自动解压；release 镜像可从 `oscomp/testsuits-for-oskernel` 的 `pre-20250615` release 获取（如 `gh release download pre-20250615 -R oscomp/testsuits-for-oskernel -p 'sdcard-*.img.xz'` 后解压到 `RELEASE_DIR`）。
- rootfs 模式：若 `OFFICIAL_ROOT_SRC` 存在则整体复制到 `target/official-<arch>-root/`；否则使用 `BASIC_DIR`（需先构建 `basic-rv-build` 或 `basic-la-build`）生成 basic 组测例与包装脚本。目录中存在可执行 `busybox` 时补齐 `/bin/{busybox,sh,sleep,ls}`。
- `official-full-image` 的 release 模式会提取套件顶层文件、`basic/` 与 `lib/`（`OFFICIAL_SUITE=musl` 时同样提取 `/glibc/lib` 到根 `glibc/`），按 `OFFICIAL_FULL_EXCLUDE` 与 `OFFICIAL_GROUP` 生成全部组的包装脚本；rootfs 模式直接复制 `OFFICIAL_FULL_SRC` 并补齐 busybox 链接。原始 release 镜像不被修改，`ltp`（默认 1.6 GB）不进入普通测试镜像以控制内存开销。
- 测试镜像准备同时修正环境夹具：恢复 release 顶层 `100755` 文件的可执行位，为无 shebang 的 `run-static.sh`/`run-dynamic.sh` 添加 `#!/bin/sh`，把 `lmbench` 的 `hello` 脚本重写为 `exec /<suite>/lmbench_all hello "$@"`，写入包含 `ip`/`icmp`/`tcp`/`udp`/`ipv6`/`icmpv6` 的 `/etc/protocols`，并在 `TESTSUITE_REPO/scripts/unixbench/sort.src` 存在时复制到套件目录。
- `basic-rv-build`/`basic-la-build` 从 `TESTSUITE_REPO/basic/user` 构建 32 个 basic 测例供 `basic-smoke`、`official-image` 的 rootfs 回退与 basic 组校验使用；`basic-rv-build` 复制并修正 CMakeLists 后以 `make ARCH=riscv64 CHAPTER=7 MODE=release binary` 构建，`basic-la-build` 使用 loongarch 交叉编译器生成 `libulib.a` 与测例。

### 官方 QEMU 参数与校验

`official-test` 与 `official-full` 依赖 `all`，使用官方命令行（默认值由上面的变量给出）：

- 通用参数：`-kernel kernel-<arch> -m 1G -nographic -smp 1 -drive file=<官方镜像>,if=none,format=raw,id=x0 -no-reboot -icount shift=1,align=off,sleep=off -rtc base=utc,clock=vm`。
- riscv64：`-machine virt -bios default`，块设备 `-device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0`，网络 `-device virtio-net-device,netdev=net0 -netdev user,id=net0`；若仓库根存在 `disk.img`，追加 `-drive file=disk.img,if=none,format=raw,id=x1 -device virtio-blk-device,drive=x1,bus=virtio-mmio-bus.1`。
- loongarch64：不附加 `-machine`/`-bios`，块设备 `-device virtio-blk-pci,drive=x0`（根据本机 QEMU 是否列出 `virtio-mmio` 可能附加 `bus=virtio-mmio-bus.0`），网络 `-device virtio-net-pci,netdev=net0 -netdev user,id=net0,hostfwd=tcp::5555-:5555,hostfwd=udp::5555-:5555`；若根目录存在 `disk-la.img`，追加对应 `id=x1` 的 `virtio-blk-pci` 设备。
- 运行时 QEMU 输出实时显示并保存到 `target/official-<arch>.log`（或 full 日志）；命令退出码必须为 0。`official-test` 校验日志中的测试组 START/END 标记与 `target/official-<arch>-root/` 中 `*_testcode.sh` 一致且无缺组；若包含 `basic` 组，则调用 `test_runner.py` 生成 `target/official-<arch>.log.json` 并要求全部测例通过。`official-test` 与 `official-full` 均扫描日志，出现 `testcase .* fail`、`^FAIL `、`[[:space:]]FAIL .*\[status`、`sigtimedwait failed`、`Invalid argument`、`end: fail`、`kernel panic`、动态加载器错误 `cannot open shared object file`、`Memory allocation failed`、`can't execute`、`Exec format error` 或 `unable to become a daemon` 时判定失败；`official-full` 同样校验组标记。
- `official-image` 的 release 模式依赖宿主机 `debugfs`/`mkfs.ext4`；未提供 release 镜像时自动回退 rootfs 模式（需要 `testsuite/root*` 或可构建的 basic 源）。

### 官方全量并行 runner（official-full-parallel）

`make official-full-parallel` 调用 `scripts/run_official_full_parallel.py`，用于在宿主机上并行运行多个官方测试组：

- 常用覆盖变量：`OFFICIAL_ARCH`（默认 `riscv64`）、`JOBS`（默认 `4`）、`OFFICIAL_GROUP`（显式指定组列表，空白或逗号分隔；为空时从 `OFFICIAL_RELEASE_IMG` 的 `/OFFICIAL_SUITE` 目录用 `debugfs ls -p` 发现 `*_testcode.sh` 并排除 `OFFICIAL_FULL_EXCLUDE`）、`OFFICIAL_FULL_TIMEOUT`（默认 `0` 秒，禁用外部 timeout）、`OFFICIAL_FULL_GROUP_TIMEOUTS`（每组 `GROUP=SECONDS` 覆盖，`0` 关闭外部超时）、`OFFICIAL_FULL_PORT_BASE`（默认 `5600`）、`OFFICIAL_SUITE`、`OFFICIAL_RELEASE_IMG`、`OFFICIAL_FULL_EXCLUDE`。
- 默认工作目录按套件隔离：glibc 为 `target/official-full-parallel-<arch>/`，非 glibc 套件为 `target/official-full-parallel-<arch>-<suite>/`，避免不同套件的并行日志/状态互相覆盖。运行前默认执行一次 `make all` 并写入该目录的 `make-all.log`；直接调用脚本可传 `--skip-build`、`--group-timeouts` 或 `--base-dir` 等参数（`python3 scripts/run_official_full_parallel.py --help` 列出全部 CLI 选项）。
- 每组工作目录为 `<base_dir>/<safe_group>/`，包含独立 `root/`、`image.img`、`log` 与 `make.log`；组内调用 `make ARCH=... GROUP=<g> OFFICIAL_GROUP=<g> OFFICIAL_SUITE=... OFFICIAL_FULL_ROOT=... OFFICIAL_FULL_IMG=... OFFICIAL_FULL_LOG=... OFFICIAL_FULL_TIMEOUT=... OFFICIAL_NET=... official-full-image official-full-run`。每组清理旧的 root、镜像与日志后重新生成镜像。
- 每组使用独立网络端口：`OFFICIAL_NET` 按组序号 `i` 将 `hostfwd=tcp::<PORT_BASE+i>-:5555` 与 `hostfwd=udp::<PORT_BASE+i>-:5555` 绑定到 guest 5555，避免并行 QEMU 的 hostfwd 冲突；`OFFICIAL_FULL_PORT_BASE` 需避开本机已占用端口。
- 每组的 QEMU 输出保存到该组 `log`，`make` 的输出保存到 `make.log`；运行器按组打印 `[PASS]`/`[FAIL] <group> <elapsed>s port=<port> log=<log>` 及最终汇总，任一组的 Makefile 校验失败返回非零时整体失败。
- 正常结束与超时：内核完成全部组后主动关机（riscv64 SBI SRST、loongarch64 ACPI GED S5），QEMU 以退出码 0 结束并视为通过；Makefile 用 `timeout --foreground $(OFFICIAL_FULL_TIMEOUT)`（该组值为 `0` 时不包 `timeout`）包住 QEMU，超时后 `timeout` 发送 SIGTERM 并返回非零，运行器还会检测日志中的 `terminating on signal 15` 并在结果中标记 `timeout`。`OFFICIAL_FULL_TIMEOUT` 是宿主机墙钟秒数，并行组争用 CPU 或 `-icount` 下 guest 时间较慢时会放大实际耗时。
- `iozone` 与 `unixbench` 在 `-icount` 下 guest 时间推进缓慢（riscv64 实测约 585–900 秒）；默认关闭外部 timeout，由 guest 自然关机；需要调试卡死时可显式设置 `OFFICIAL_FULL_TIMEOUT=<秒>`。

## 构建流程与组件依赖

- 根 workspace 成员：`ostd`、`kernel`、`virtio`、`tests`、`syscall-macros`、`console`。
- `ostd` 依赖 `ax-memory-addr`（地址类型封装）、`bitflags`、`buddy_system_allocator`（`use_spin` 与 `alloc` feature）、`spin`（`lazy`/`once`）；全部为源码 vendored。
- `kernel` 是库 `sparkle_kernel` 与二进制 `sparkle-kernel` 的组合，依赖 `bitflags`、`ext4-view` 1.0.0、`ostd`、`sparkle-syscall-macros`、`sparkle-console`、`spin`、`virtio`、`log`，不依赖测试库；`kernel/src/fs/ext4.rs` 通过只读 `ext4-view` 访问文件系统。
- `tests` 是库 `sparkle_tests` 与测试二进制 `sparkle-test-kernel` 的组合，依赖 `sparkle-kernel`、`ostd`、`sparkle-console`、`ext4-view`；测试二进制链接内核库与测试库，使用自定义 `kernel_main` 运行页分配器、frame-lock/COW 回归测试与磁盘测试。
- `kernel/src/driver/virtio/` 在 `ostd` 的 DMA/MMIO 原语上实现 `virtio::Transport`（MMIO 与 PCI 传输）与 `virtio::DmaBuffer` 适配器，并通过 `sparkle_kernel::driver` 暴露 `VirtioBlk`、`probe_block`、`VirtioNet`、`probe_net`、`BlockError`、`SECTOR_SIZE`；`virtio` 不依赖 `ostd`，`ostd` 不依赖 `virtio`；`VirtioNet` 仅完成设备复位、特性协商与收发队列配置，尚未接入内核网络栈。
- `syscall-macros` 是过程宏 crate（`sparkle-syscall-macros`），提供 `#[syscall_api]` 与 `#[syscall(Name, Num)]`，为各子系统 API 模块生成 syscall 枚举与基于 `match` 的 `dispatch`。
- `kernel/build.rs` 按目标架构注入链接脚本 `ostd/src/hal/linker/<arch>.ld` 与 `--gc-sections`，并编译嵌入用户态 `/init`；`ostd/build.rs` 读取 `SPARKLE_*` 环境变量并设置 `rerun-if-env-changed`。
- 链接地址：riscv64 `0x80200000`，loongarch64 `0x200000`；产物为静态 ELF，不依赖动态链接器。
- 第三方 crate（含 `ext4-view`、`buddy_system_allocator`、`ax-memory-addr`、`spin`、`log`、过程宏依赖等）以源码形式位于 `vendor/`，离线构建；评测 clone 会过滤隐藏文件与目录，`vendor-restore` 从 `vendor-hidden.tar` 恢复 `vendor/` 的隐藏元数据。
- 根 `Cargo.toml` 的 release profile 为 `panic = "abort"`、`opt-level = 2`、`lto = true`、`codegen-units = 1`。

## 评测约束

- 评测在项目根目录执行 `make all`，必须生成根目录下的 ELF 文件 `kernel-rv` 与 `kernel-la`。
- 评测用 QEMU 以 `-kernel kernel-rv` / `-kernel kernel-la` 启动，并附加 `-smp`、`-m`、`-drive`（EXT4 测试磁盘）、virtio-blk/net、`-icount`、`-no-reboot` 等参数；当前官方测试目标默认使用 `-m 1G -smp 1 -icount shift=1,align=off,sleep=off -no-reboot -rtc base=utc,clock=vm`。
- 内核输出测试结果后必须主动关机，使 QEMU 进程退出：riscv64 通过 SBI SRST，loongarch64 通过 ACPI GED S5。
- 评测 clone 仓库时过滤所有隐藏文件与目录；构建不得依赖 `.cargo` 等隐藏目录，`vendor/` 隐藏元数据通过非隐藏的 `vendor-hidden.tar` 恢复。
- 构建期间禁止在线下载依赖，禁止提交二进制第三方库；第三方库必须以源码形式随仓库提交。
- 不生成 `disk.img`/`disk-la.img`（仅在已存在时作为 `x1` 辅助磁盘附加到官方 QEMU 命令）。

## 当前行为

- `make all` 生成的两个正常内核均执行同一结构：`kernel_main` 初始化日志、内核堆与物理页分配器（含内容页帧锁表），随后在 `fs::init()` 中探测 virtio-blk、只读挂载 EXT4、安装根文件系统（含创建 `/tmp`）与内嵌 `/init`，再通过 `task::run_init()` 进入用户态 `/init`。`start_init` 启用 supervisor timer 中断，用户态进程可被 timer 抢占以处理 `ITIMER_REAL`/睡眠/futex/poll 超时与 pending 信号；信号经 `rt_sigframe` 与固定 `rt_sigreturn` trampoline 投递，阻塞等待可被信号打断返回 `EINTR`。文件描述符由共享 `FileDescription`/`FdTable`/`FileObject` 分派，解除链接文件保留快照；内核同时提供 loopback IPv4/IPv6 TCP/UDP socket 栈；virtio-net 仅作为设备探测/协商基础存在而未接入该栈。用户态任务完成或调度器无剩余任务时调用 `hal::exit(0)` 主动关机；panic 或无法加载 `/init` 时 `exit(1)`。riscv64 通过 virtio-mmio 探测块设备，loongarch64 通过 PCI ECAM/MMIO 探测块设备。
- `check-block` 与 `smoke-block` 使用 `sparkle-test-kernel`，其 `kernel_main` 先运行页分配器自测与 frame-lock/COW 回归测试（失败则 `exit(1)`），再由 `run_disk_tests` 根据磁盘内容自动选择块设备正确性测试或 EXT4 smoke 测试，完成后 `exit(0)`；测试内核不运行用户态 init。
- `user-smoke`/`user-smoke-la` 使用正常内核加仅含 `basic/hello` 的 EXT4 镜像，验证用户态 `write`/`getpid`/`exit` 路径；`basic-smoke` 使用 riscv64 正常内核运行 32 个 basic 测例。
- `official-test` 在官方测试镜像上运行所选测试组并由内嵌 `/init` 依次调用 busybox 脚本或直接执行测例；`official-full` 运行镜像中的完整套件（release 模式生成镜像时默认排除 `ltp`）；`official-full-run` 的 basic 结果后处理仅截取日志中的 basic 组再交给官方 `test_runner.py`（该 runner 只注册 basic 测例，避免解析 libctest 的 `START/END` 标记时报错）；`official-full-parallel` 将全量套件按组并行化并隔离每组镜像/日志/端口。这些目标在出现测例失败（`testcase .* fail`、`^FAIL `、`[[:space:]]FAIL .*\[status`、`sigtimedwait failed`）、`Invalid argument`、`end: fail`、内核 panic、动态加载器 `cannot open shared object file` 错误或非零退出码时返回失败。
- 当前官方测试状态：riscv64 的 glibc/musl 快速组、`iozone`、`unixbench` 与 `musl libctest` 均在 `timeout 0` 下自然退出并通过；`glibc libctest` 自然退出，剩余 36 个基线/环境失败（glibc 语义差异、locale、`libgcc_s.so.1`）；loongarch64 全部 22 组自然退出，glibc/musl 各 10/11 组通过（双套件 `unixbench` 均通过），残留为上述 glibc `libctest` 环境项与 musl libc sched 桩 `-ENOSYS`；双侧单次启动全量 glibc 均跑完 11 组且无 panic/分配失败/超时，`unixbench SHELL16` 依赖需求分页用户栈控制物理页峰值；静态 glibc `fwscanf`/`fgetwc_buffering` 缺陷由 host qemu-user 复现。
