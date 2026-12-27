//! Physical page allocator backed by `buddy_system_allocator::FrameAllocator`.

use buddy_system_allocator::LockedFrameAllocator;
use core::sync::atomic::{AtomicBool, Ordering};

pub use ax_memory_addr::{MemoryAddr, PhysAddr, VirtAddr};

ax_memory_addr::def_usize_addr! {
    /// A virtual address in a user process address space.
    pub type UserAddr;
}

ax_memory_addr::def_usize_addr_formatter! {
    UserAddr = "UA:{}";
}

mod address_space;
mod frame;
pub(crate) mod frame_lock;
pub use address_space::AddressSpace;
pub(crate) use address_space::PagingArch;
pub use address_space::{PageTable, RootPageNumber};
pub use frame::FrameTracker;

/// Checks the frame-lock table's range, indexing, and exclusion invariants.
///
/// Requires [`init`] to have initialized the frame-lock table.
#[doc(hidden)]
pub fn frame_lock_self_check() -> Result<(), &'static str> {
    frame_lock::self_check()
}

pub use crate::hal::PAGE_SIZE;

bitflags::bitflags! {
    /// User page access permissions.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct UserPerm: u8 {
        const READ = 1;
        const WRITE = 2;
        const EXEC = 4;
    }
}

const FRAME_ORDER: usize = 33;

static FRAMES: LockedFrameAllocator<FRAME_ORDER> = LockedFrameAllocator::new();
static INIT: AtomicBool = AtomicBool::new(false);

/// Initializes the frame allocator with the byte range `[start, end)`.
pub fn init(start: PhysAddr, end: PhysAddr) {
    let start = start.as_usize();
    let end = end.as_usize();
    if start >= end || INIT.swap(true, Ordering::AcqRel) {
        return;
    }
    assert!(
        start % PAGE_SIZE == 0 && end % PAGE_SIZE == 0,
        "physical memory range must be page aligned"
    );
    frame_lock::init(PhysAddr::from_usize(start), PhysAddr::from_usize(end));
    FRAMES.lock().add_frame(start / PAGE_SIZE, end / PAGE_SIZE);
}

/// Allocates `count` contiguous pages; the buddy allocator rounds the size up
/// to a power of two and returns the first page address.
pub fn alloc_pages(count: usize) -> Option<PhysAddr> {
    if count == 0 {
        return None;
    }
    FRAMES
        .lock()
        .alloc(count)
        .map(|frame| PhysAddr::from_usize(frame * PAGE_SIZE))
}

/// Frees `count` pages previously returned by `alloc_pages`.
pub fn free_pages(addr: PhysAddr, count: usize) {
    let raw = addr.as_usize();
    if count == 0 || raw % PAGE_SIZE != 0 {
        debug_assert!(
            false,
            "free_pages called with zero-pages or unaligned address"
        );
        return;
    }
    FRAMES.lock().dealloc(raw / PAGE_SIZE, count);
}
