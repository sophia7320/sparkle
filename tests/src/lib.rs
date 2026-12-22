//! Kernel self-tests linked into the kernel binary during test builds.

#![no_std]

mod block;
mod ext4;

pub use block::run_block_correctness;
pub use ext4::run_ext4_smoke;
