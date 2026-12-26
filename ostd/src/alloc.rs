//! Kernel heap allocator backed by the `buddy_system_allocator` crate.
//!
//! The static heap lives in `.bss`; `init` must be called before any heap
//! allocation. All unsafe setup is confined to this module.

use buddy_system_allocator::LockedHeap;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;

const HEAP_MB: usize = match option_env!("SPARKLE_HEAP_MB") {
    Some(value) => crate::config::parse_usize(value.as_bytes(), 32),
    None => 32,
};
pub const HEAP_SIZE: usize = HEAP_MB * 1024 * 1024;
const HEAP_ORDER: usize = 32;

#[repr(align(4096))]
#[allow(dead_code)]
struct HeapStorage([u8; HEAP_SIZE]);

static mut HEAP: HeapStorage = HeapStorage([0; HEAP_SIZE]);

static HEAP_ALLOCATOR: spin::Lazy<LockedHeap<HEAP_ORDER>> = spin::Lazy::new(|| {
    let heap = LockedHeap::empty();
    // SAFETY: `HEAP` is the aligned static storage of size `HEAP_SIZE`; the
    // lazy initializer runs exactly once.
    let base = ptr::addr_of_mut!(HEAP) as usize;
    unsafe {
        heap.lock().init(base, HEAP_SIZE);
    }
    heap
});

/// Global allocator facade registered by the kernel binary.
pub struct KernelAllocator;

/// Initializes the static heap. Safe to call more than once.
pub fn init() {
    let _ = &*HEAP_ALLOCATOR;
}

fn allocator() -> &'static LockedHeap<HEAP_ORDER> {
    &HEAP_ALLOCATOR
}

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the `GlobalAlloc::alloc` contract.
        unsafe { allocator().alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds the `GlobalAlloc::dealloc` contract.
        unsafe { allocator().dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the `GlobalAlloc::alloc_zeroed` contract.
        unsafe { allocator().alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller upholds the `GlobalAlloc::realloc` contract.
        unsafe { allocator().realloc(ptr, layout, new_size) }
    }
}
