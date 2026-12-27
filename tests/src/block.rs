use sparkle_console::println;
use sparkle_kernel::driver::{BlockError, SECTOR_SIZE, VirtioBlk, probe_block};

pub fn run_block_correctness() {
    let Some(blk) = probe_block() else {
        println!("block correctness: no virtio-blk device");
        return;
    };
    run_block_correctness_with(blk);
}

pub(crate) fn run_block_correctness_with(mut blk: VirtioBlk) {
    if check_block_correctness(&mut blk) {
        println!("block correctness: OK");
    } else {
        println!("block correctness: FAILED");
    }
}

fn check_block_correctness(blk: &mut VirtioBlk) -> bool {
    let capacity = blk.capacity_sectors();
    if capacity == 0 {
        println!("block correctness: zero capacity");
        return false;
    }

    let mut pattern = [0u8; 4096];
    for (i, byte) in pattern.iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(3).wrapping_add(7);
    }
    if let Err(err) = blk.write_sectors(0, &pattern) {
        println!("block correctness: write 4K failed: {:?}", err);
        return false;
    }

    let mut readback = [0u8; 4096];
    if let Err(err) = blk.read_sectors(0, &mut readback) {
        println!("block correctness: read 4K failed: {:?}", err);
        return false;
    }
    if readback != pattern {
        println!("block correctness: 4K readback mismatch");
        return false;
    }

    let mut sector = [0u8; SECTOR_SIZE];
    for (i, byte) in sector.iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(5).wrapping_add(11);
    }
    if let Err(err) = blk.write_sectors(8, &sector) {
        println!("block correctness: write sector failed: {:?}", err);
        return false;
    }

    let mut sector_readback = [0u8; SECTOR_SIZE];
    if let Err(err) = blk.read_sectors(8, &mut sector_readback) {
        println!("block correctness: read sector failed: {:?}", err);
        return false;
    }
    if sector_readback != sector {
        println!("block correctness: sector readback mismatch");
        return false;
    }

    if let Err(err) = blk.read_sectors(0, &mut readback) {
        println!("block correctness: reread 4K failed: {:?}", err);
        return false;
    }
    if readback != pattern {
        println!("block correctness: 4K clobbered by sector write");
        return false;
    }

    if blk.read_sectors(capacity, &mut sector) != Err(BlockError::OutOfRange) {
        println!("block correctness: out-of-range read not rejected");
        return false;
    }
    if blk.write_sectors(capacity, &sector) != Err(BlockError::OutOfRange) {
        println!("block correctness: out-of-range write not rejected");
        return false;
    }
    let mut short = [0u8; 100];
    if blk.read_sectors(0, &mut short) != Err(BlockError::InvalidArgument) {
        println!("block correctness: misaligned length not rejected");
        return false;
    }
    let mut too_big = [0u8; 16384 + 512];
    if blk.read_sectors(0, &mut too_big) != Err(BlockError::InvalidArgument) {
        println!("block correctness: oversized request not rejected");
        return false;
    }
    if blk.read_sectors(u64::MAX, &mut sector) != Err(BlockError::OutOfRange) {
        println!("block correctness: overflow sector not rejected");
        return false;
    }
    let mut empty: [u8; 0] = [];
    if blk.read_sectors(0, &mut empty) != Ok(()) {
        println!("block correctness: empty read not accepted");
        return false;
    }

    true
}
