//! Filesystem subsystem.

#[cfg(all(feature = "selftest", not(feature = "block-correctness")))]
mod ext4;

#[cfg(all(feature = "selftest", not(feature = "block-correctness")))]
pub use ext4::mount;

pub mod api;
