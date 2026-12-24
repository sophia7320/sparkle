//! Kernel heap allocator backed by the `buddy_system_allocator` crate.
//!
//! The static heap lives in `.bss`; `init` must be called before any heap
//! allocation. All unsafe setup is confined to this module.

use buddy_system_allocator::LockedHeap;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};

pub const HEAP_SIZE: usize = 8 * 1024 * 1024;
const HEAP_ORDER: usize = 32;

#[repr(align(4096))]
#[allow(dead_code)]
struct HeapStorage([u8; HEAP_SIZE]);

static mut HEAP: HeapStorage = HeapStorage([0; HEAP_SIZE]);
static HEAP_ALLOCATOR: LockedHeap<HEAP_ORDER> = LockedHeap::empty();
static INIT: AtomicBool = AtomicBool::new(false);

/// Global allocator facade registered by the kernel binary.
pub struct KernelAllocator;

/// Initializes the static heap. Safe to call more than once.
pub fn init() {
    if INIT.swap(true, Ordering::AcqRel) {
        return;
    }
    let base = ptr::addr_of_mut!(HEAP) as usize;
    // SAFETY: `base` points to the aligned static `HEAP` storage of size
    // `HEAP_SIZE`, and `INIT` ensures this initialization runs once.
    unsafe {
        HEAP_ALLOCATOR.lock().init(base, HEAP_SIZE);
    }
}

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the `GlobalAlloc::alloc` contract.
        unsafe { HEAP_ALLOCATOR.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds the `GlobalAlloc::dealloc` contract.
        unsafe { HEAP_ALLOCATOR.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the `GlobalAlloc::alloc_zeroed` contract.
        unsafe { HEAP_ALLOCATOR.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller upholds the `GlobalAlloc::realloc` contract.
        unsafe { HEAP_ALLOCATOR.realloc(ptr, layout, new_size) }
    }
}
