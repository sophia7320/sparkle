use alloc::vec;
use ostd::mm::{MemoryAddr, UserAddr};

use crate::fs::vfs::with_vfs;
use crate::syscall::{Errno, SyscallResult};
use crate::task::process::{wait_pipe_read, wait_pipe_write, wake_pipe_readers, wake_pipe_writers};

use super::{copy_from_user, copy_to_user};

pub(super) fn read_pipe(id: usize, addr: UserAddr, len: usize, nonblock: bool) -> SyscallResult {
    use crate::fs::fs_impls::mem::PIPE_CAPACITY;
    let want = core::cmp::min(len, PIPE_CAPACITY);
    if want == 0 {
        return Ok(0);
    }
    let count = if want <= 256 {
        let mut stack = [0u8; 256];
        let count = with_vfs(|vfs| vfs.pipe_read(id, &mut stack[..want]))
            .flatten()
            .ok_or(Errno::EBADF)?;
        copy_to_user(addr, &stack[..count])?;
        count
    } else {
        let mut buf = vec![0u8; want];
        let count = with_vfs(|vfs| vfs.pipe_read(id, &mut buf))
            .flatten()
            .ok_or(Errno::EBADF)?;
        copy_to_user(addr, &buf[..count])?;
        count
    };
    if count == 0 {
        if nonblock {
            return Err(Errno::EAGAIN);
        }
        let _ = wait_pipe_read(id, addr, len);
        return Ok(0);
    }
    wake_pipe_writers(id);
    Ok(count as isize)
}

pub(super) fn write_pipe(id: usize, addr: UserAddr, len: usize, nonblock: bool) -> SyscallResult {
    let mut total = 0usize;
    let mut chunk = [0u8; 4096];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_from_user(va, &mut chunk[..want])?;
        let count = with_vfs(|vfs| vfs.pipe_write(id, &chunk[..want]))
            .flatten()
            .ok_or(Errno::EBADF)?;
        if count == 0 {
            if total == 0 {
                if nonblock {
                    return Err(Errno::EAGAIN);
                }
                if wait_pipe_write(id) {
                    return Ok(0);
                }
                return Err(Errno::EPIPE);
            }
            break;
        }
        total += count;
    }
    if total > 0 {
        wake_pipe_readers(id);
        crate::task::process::request_resched();
    }
    Ok(total as isize)
}
