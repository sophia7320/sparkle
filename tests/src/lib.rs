//! Kernel self-tests linked into the test kernel binary.

#![no_std]

use ext4_view::{Ext4, Ext4Error};
use sparkle_kernel::driver::{VirtioBlk, probe_block};

mod block;
mod ext4;
mod frame_lock;
mod page;

pub use block::run_block_correctness;
pub use ext4::run_ext4_smoke;
pub use frame_lock::run_frame_lock_tests;
pub use page::run_page_allocator;

const EXT4_SUPERBLOCK_MAGIC: u16 = 0xEF53;
const EXT4_MAGIC_OFFSET: usize = 0x438;

/// Selects the disk test based on the image content.
pub fn run_disk_tests(mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>) {
    let Some(mut blk) = probe_block() else {
        sparkle_console::println!("virtio-blk: not found");
        return;
    };
    let mut buf = [0u8; 4096];
    let is_ext4 = blk.read_sectors(0, &mut buf).is_ok()
        && u16::from_le_bytes([buf[EXT4_MAGIC_OFFSET], buf[EXT4_MAGIC_OFFSET + 1]])
            == EXT4_SUPERBLOCK_MAGIC;

    if is_ext4 {
        ext4::run_ext4_smoke_with(blk, mount);
    } else {
        block::run_block_correctness_with(blk);
    }
}
