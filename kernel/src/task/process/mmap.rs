//! Syscall-side memory mapping entry points.

use ostd::mm::{UserAddr, UserPerm};

use crate::fs::fd::FileObject;
use crate::syscall::{Errno, SyscallResult};

use super::{TASK_MANAGER, find_proc_mut, with_current_process};

pub(super) const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
pub(super) const MAP_NORESERVE: usize = 0x4000;
// A single committed demand allocation stays bounded so oversized allocations
// fail with ENOMEM instead of exhausting the shared frame pool.
pub(super) const MAX_SINGLE_ALLOC_BYTES: usize = 20 * 1024 * 1024;

pub fn brk_current(addr: UserAddr) -> SyscallResult {
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.brk(addr).map(|brk| brk.as_usize() as isize)
    })
    .unwrap_or(Err(Errno::EINVAL))
}

pub fn mmap_current(
    addr: UserAddr,
    len: usize,
    prot: usize,
    flags: usize,
    fd: isize,
    offset: usize,
) -> SyscallResult {
    let (space, file_desc) = {
        let mut guard = TASK_MANAGER.lock();
        let state = guard.as_mut().ok_or(Errno::EINVAL)?;
        let current = state.current;
        let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?.share();
        let file_desc = if flags & MAP_ANONYMOUS != 0 {
            None
        } else if fd < 0 {
            return Err(Errno::EBADF);
        } else {
            match proc.fds.get(fd as usize) {
                Some(FileObject::File(desc)) => Some(desc),
                _ => return Err(Errno::EBADF),
            }
        };
        (space, file_desc)
    };
    let file_data = match file_desc {
        Some(desc) => Some(desc.mmap_data()?),
        None => None,
    };
    space.mmap(addr, len, prot, flags, file_data.as_deref(), offset)
}

pub fn munmap_current(addr: UserAddr, len: usize) -> SyscallResult {
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.munmap(addr, len)
    })
    .ok_or(Errno::EINVAL)?
}

pub fn mprotect_current(addr: UserAddr, len: usize, prot: usize) -> SyscallResult {
    let perm = UserPerm::from_bits_truncate(prot as u8);
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.mprotect(addr, len, perm)
    })
    .ok_or(Errno::EINVAL)?
}
