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

use crate::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

mod address_space;
mod frame;
#[cfg(target_arch = "riscv64")]
pub use address_space::TrapFrame;
pub use address_space::{AddressSpace, enter_user};
#[cfg(target_arch = "riscv64")]
pub use address_space::enter_user_root_phys;
#[cfg(target_arch = "riscv64")]
pub use address_space::{PageTable, RootPageNumber};
pub use frame::FrameTracker;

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

/// Number of per-physical-page locks in the static lock table.
///
/// Current platform RAM ranges are 16 MiB (4096 pages) aligned to this table.
const FRAME_LOCK_COUNT: usize = 4096;

static FRAMES: LockedFrameAllocator<FRAME_ORDER> = LockedFrameAllocator::new();
static FRAME_LOCKS: [RwLock<()>; FRAME_LOCK_COUNT] = [const { RwLock::new(()) }; FRAME_LOCK_COUNT];
static INIT: AtomicBool = AtomicBool::new(false);

fn frame_lock_index(phys_addr: PhysAddr) -> usize {
    (phys_addr.as_usize() / PAGE_SIZE) & (FRAME_LOCK_COUNT - 1)
}

/// Acquires the read lock protecting the physical page containing `phys_addr`.
pub fn lock_page_read(phys_addr: PhysAddr) -> RwLockReadGuard<'static, ()> {
    FRAME_LOCKS[frame_lock_index(phys_addr)].read()
}

/// Acquires the write lock protecting the physical page containing `phys_addr`.
pub fn lock_page_write(phys_addr: PhysAddr) -> RwLockWriteGuard<'static, ()> {
    FRAME_LOCKS[frame_lock_index(phys_addr)].write()
}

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
    let pages = (end - start) / PAGE_SIZE;
    assert!(
        pages <= FRAME_LOCK_COUNT,
        "physical memory range exceeds per-frame lock table"
    );
    assert!(
        (start / PAGE_SIZE) % FRAME_LOCK_COUNT == 0,
        "physical memory base must be aligned to the per-frame lock table"
    );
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
        debug_assert!(false, "free_pages called with zero-pages or unaligned address");
        return;
    }
    FRAMES.lock().dealloc(raw / PAGE_SIZE, count);
}
