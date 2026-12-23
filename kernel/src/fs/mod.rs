//! Filesystem subsystem.

#[cfg(all(feature = "selftest", not(feature = "block-correctness")))]
mod ext4;

#[cfg(all(feature = "selftest", not(feature = "block-correctness")))]
pub use ext4::mount;

pub mod api;

#[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
pub mod vfs;
