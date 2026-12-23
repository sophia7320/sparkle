//! Task and process management subsystem.

pub mod api;

#[cfg(target_arch = "riscv64")]
mod elf;
#[cfg(target_arch = "riscv64")]
pub(crate) mod process;
#[cfg(target_arch = "riscv64")]
mod init;

#[cfg(target_arch = "riscv64")]
pub use init::run_init;
