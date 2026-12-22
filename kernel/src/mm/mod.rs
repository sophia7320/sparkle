//! Memory management subsystem.

#[global_allocator]
static ALLOCATOR: ostd::alloc::KernelAllocator = ostd::alloc::KernelAllocator;

pub fn init() {
    ostd::alloc::init();
}
