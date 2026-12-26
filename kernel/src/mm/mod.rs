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
    let len = data.len();
    let copied = crate::task::process::with_current_process(|proc| {
        let space = proc.space.as_ref()?;
        space.with_user_read(addr, len, |buffers| {
            let mut dst = data.iter_mut();
            for buffer in buffers {
                for &byte in *buffer {
                    if let Some(slot) = dst.next() {
                        *slot = byte;
                    }
                }
            }
            dst.next().is_none()
        })
    })
    .flatten()
    .unwrap_or(false);
    if copied { Ok(()) } else { Err(Errno::EFAULT) }
}

pub fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno> {
    let len = data.len();
    let copied = crate::task::process::with_current_process(|proc| {
        let space = proc.space.as_ref()?;
        space.with_user_write(addr, len, |buffers| {
            let mut src = data.iter();
            for buffer in buffers {
                for slot in buffer.iter_mut() {
                    if let Some(&byte) = src.next() {
                        *slot = byte;
                    }
                }
            }
            src.next().is_none()
        })
    })
    .flatten()
    .unwrap_or(false);
    if copied { Ok(()) } else { Err(Errno::EFAULT) }
}

pub mod api;
