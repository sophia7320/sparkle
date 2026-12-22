//! Kernel heap allocator backed by the `buddy_system_allocator` crate.
//!
//! The static heap lives in `.bss`; `init` must be called before any heap
//! allocation. All unsafe setup is confined to this module.

use buddy_system_allocator::LockedHeap;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use core::sync::atomic::{AtomicBool, Ordering};

pub const HEAP_SIZE: usize = 2 * 1024 * 1024;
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
    let base = ptr::addr_of_mut!(HEAP) as *mut u8 as usize;
    unsafe {
        HEAP_ALLOCATOR.lock().init(base, HEAP_SIZE);
    }
}

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { HEAP_ALLOCATOR.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { HEAP_ALLOCATOR.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { HEAP_ALLOCATOR.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        unsafe { HEAP_ALLOCATOR.realloc(ptr, layout, new_size) }
    }
}
