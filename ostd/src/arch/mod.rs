#[cfg(target_arch = "riscv64")]
mod riscv64;
#[cfg(target_arch = "riscv64")]
pub use riscv64::{console_write, exit, halt};

#[cfg(target_arch = "loongarch64")]
mod loongarch64;
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::{console_write, exit, halt};

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
compile_error!("ostd only supports riscv64 and loongarch64");
