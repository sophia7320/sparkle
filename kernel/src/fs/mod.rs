//! Filesystem subsystem.

#[allow(dead_code)]
mod ext4;

#[allow(unused_imports)]
pub use ext4::mount;

pub mod api;

#[cfg(target_arch = "riscv64")]
pub mod vfs;
