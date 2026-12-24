use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let arch = env::var("CARGO_CFG_TARGET_ARCH")
        .expect("CARGO_CFG_TARGET_ARCH is set by Cargo");
    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"),
    );
    let root = manifest_dir
        .parent()
        .expect("kernel manifest lives under the workspace root");

    let script = root
        .join("ostd/src/hal/linker")
        .join(format!("{arch}.ld"));

    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rustc-link-arg=-T{}", script.display());
    println!("cargo:rustc-link-arg=--gc-sections");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("sparkle-init");
    if arch == "riscv64" {
        let src = root.join("tests/user/init.c");
        let start = root.join("tests/user/init_start.S");
        println!("cargo:rerun-if-env-changed=SPARKLE_INIT_CC");
        let cc = env::var("SPARKLE_INIT_CC").unwrap_or_else(|_| "riscv64-linux-gnu-gcc".into());
        println!("cargo:rerun-if-changed={}", src.display());
        println!("cargo:rerun-if-changed={}", start.display());
        let status = Command::new(&cc)
            .args([
                "-march=rv64gc",
                "-mabi=lp64d",
                "-nostdlib",
                "-static",
                "-no-pie",
                "-ffreestanding",
                "-fno-builtin",
                "-fno-stack-protector",
                "-O2",
                "-Wl,-Ttext=0x1000",
                "-Wl,-e,_start",
            ])
            .arg("-o")
            .arg(&out)
            .arg(&src)
            .arg(&start)
            .status()
            .unwrap_or_else(|err| panic!("failed to run init compiler {cc}: {err}"));
        if !status.success() {
            panic!("failed to compile embedded user init");
        }
    } else {
        std::fs::write(&out, b"").expect("failed to create placeholder init");
    }
}
