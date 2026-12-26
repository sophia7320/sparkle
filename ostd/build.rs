use std::env;

fn main() {
    let vars = [
        ("SPARKLE_FRAME_POOL_MB", "128"),
        ("SPARKLE_HEAP_MB", "32"),
        ("SPARKLE_FRAME_CACHE_PAGES", "256"),
        ("SPARKLE_DMA_POOL_KB", "64"),
    ];
    for (name, default) in vars {
        println!("cargo:rerun-if-env-changed={name}");
        let value = env::var(name).unwrap_or_else(|_| default.to_string());
        println!("cargo:rustc-env={name}={value}");
    }
}
