//! Filesystem subsystem.

#[cfg(not(feature = "block-correctness"))]
mod ext4;

#[cfg(not(feature = "block-correctness"))]
pub use ext4::mount;
