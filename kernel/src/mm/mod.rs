//! Memory management subsystem.

#[global_allocator]
static ALLOCATOR: ostd::alloc::KernelAllocator = ostd::alloc::KernelAllocator;

pub fn init() {
    ostd::alloc::init();
    let (start, end) = crate::hal::ram_range();
    ostd::mm::init(start, end);
}

pub mod api;
