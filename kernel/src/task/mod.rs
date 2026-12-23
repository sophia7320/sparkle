//! Task and process management subsystem.

pub mod api;

#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
mod basic;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
mod elf;
#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
pub(crate) mod process;

#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
pub use basic::run_basic_suite;

#[cfg(feature = "user-smoke")]
mod user;

#[cfg(feature = "user-smoke")]
pub use user::run_user_test;
