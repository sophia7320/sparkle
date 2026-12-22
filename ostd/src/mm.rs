//! Physical page allocator backed by `buddy_system_allocator::FrameAllocator`.

use buddy_system_allocator::LockedFrameAllocator;
use core::sync::atomic::{AtomicBool, Ordering};

pub const PAGE_SIZE: usize = 4096;
const FRAME_ORDER: usize = 33;

static FRAMES: LockedFrameAllocator<FRAME_ORDER> = LockedFrameAllocator::new();
static INIT: AtomicBool = AtomicBool::new(false);

/// Initializes the frame allocator with the byte range `[start, end)`.
pub fn init(start: usize, end: usize) {
    if start >= end || INIT.swap(true, Ordering::AcqRel) {
        return;
    }
    assert!(
        start % PAGE_SIZE == 0 && end % PAGE_SIZE == 0,
        "physical memory range must be page aligned"
    );
    FRAMES.lock().add_frame(start / PAGE_SIZE, end / PAGE_SIZE);
}

/// Allocates `count` contiguous pages; the buddy allocator rounds the size up
/// to a power of two and returns the first page address.
pub fn alloc_pages(count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    FRAMES
        .lock()
        .alloc(count)
        .map(|frame| frame * PAGE_SIZE)
}

/// Frees `count` pages previously returned by `alloc_pages`.
pub fn free_pages(addr: usize, count: usize) {
    if count == 0 || addr % PAGE_SIZE != 0 {
        return;
    }
    FRAMES.lock().dealloc(addr / PAGE_SIZE, count);
}
