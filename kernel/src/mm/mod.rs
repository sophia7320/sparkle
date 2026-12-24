//! Memory management subsystem.

use ostd::mm::UserAddr;

use crate::syscall::Errno;

#[global_allocator]
static ALLOCATOR: ostd::alloc::KernelAllocator = ostd::alloc::KernelAllocator;

pub fn init() {
    ostd::alloc::init();
    let (start, end) = crate::hal::ram_range();
    ostd::mm::init(start, end);
}

pub fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno> {
    let copied = crate::task::process::with_current_process(|proc| {
        proc.space
            .as_ref()
            .is_some_and(|space| space.read_user(addr, data))
    })
    .ok_or(Errno::EFAULT)?;
    if copied {
        Ok(())
    } else {
        Err(Errno::EFAULT)
    }
}

pub fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno> {
    let copied = crate::task::process::with_current_process(|proc| {
        proc.space
            .as_ref()
            .is_some_and(|space| space.write_user(addr, data))
    })
    .ok_or(Errno::EFAULT)?;
    if copied {
        Ok(())
    } else {
        Err(Errno::EFAULT)
    }
}

pub mod api;
