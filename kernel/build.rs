use std::env;
use std::path::PathBuf;
use std::process::Command;

fn compile_init(arch: &str, cc: &str, out: &PathBuf, src: &PathBuf, start: &PathBuf) -> bool {
    let mut command = Command::new(cc);
    command
        .args([
            "-nostdlib",
            "-static",
            "-ffreestanding",
            "-fno-builtin",
            "-fno-stack-protector",
            "-O2",
        ])
        .arg("-o")
        .arg(out)
        .arg(src)
        .arg(start);
    if arch == "riscv64" {
        command.args([
            "-march=rv64gc",
            "-mabi=lp64d",
            "-no-pie",
            "-Wl,-Ttext=0x1000",
            "-Wl,-e,_start",
        ]);
    } else if cc.contains("musl") {
        command.args([
            "-march=loongarch64",
            "-mabi=lp64d",
            "-fno-pic",
            "-fno-pie",
            "-mno-relax",
            "-fuse-ld=lld",
            "-Wl,--image-base=0",
            "-Wl,-Ttext=0x1000",
            "-Wl,-e,_start",
        ]);
    } else {
        command.args([
            "-march=loongarch64",
            "-mabi=lp64d",
            "-fno-pic",
            "-fno-pie",
            "-mno-relax",
            "-Wl,-Ttext=0x1000",
            "-Wl,-e,_start",
        ]);
    }
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => panic!("failed to compile embedded user init with {cc}: {status}"),
        Err(err) => {
            eprintln!("cargo:warning=failed to run user init compiler {cc}: {err}");
            false
        }
    }
}

fn main() {
    let arch = env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH is set by Cargo");
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"));
    let root = manifest_dir
        .parent()
        .expect("kernel manifest lives under the workspace root");

    let script = root.join("ostd/src/hal/linker").join(format!("{arch}.ld"));

    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rustc-link-arg=-T{}", script.display());
    println!("cargo:rustc-link-arg=--gc-sections");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("sparkle-init");
    if arch == "riscv64" || arch == "loongarch64" {
        let src = root.join("tests/user/init.c");
        let start = root.join("tests/user/init_start.S");
        println!("cargo:rerun-if-env-changed=SPARKLE_INIT_CC");
        println!("cargo:rerun-if-changed={}", src.display());
        println!("cargo:rerun-if-changed={}", start.display());
        let candidates: Vec<String> = if let Ok(cc) = env::var("SPARKLE_INIT_CC") {
            vec![cc]
        } else if arch == "riscv64" {
            vec!["riscv64-linux-gnu-gcc".to_string()]
        } else {
            vec![
                "loongarch64-linux-gnu-gcc".to_string(),
                "loongarch64-linux-musl-gcc".to_string(),
            ]
        };
        if !candidates
            .iter()
            .any(|cc| compile_init(&arch, cc, &out, &src, &start))
        {
            panic!("failed to find a user init compiler");
        }
    } else {
        std::fs::write(&out, b"").expect("failed to create placeholder init");
    }
}
