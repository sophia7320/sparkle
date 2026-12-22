//! Kernel self-tests linked into the kernel binary during test builds.

#![no_std]

mod block;
mod ext4;
mod page;

pub use block::run_block_correctness;
pub use ext4::run_ext4_smoke;
pub use page::run_page_allocator;
