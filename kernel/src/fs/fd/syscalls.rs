use alloc::string::String;
use core::sync::atomic::Ordering;
use ostd::mm::{MemoryAddr, UserAddr};

use crate::fs::vfs::TimeSpec;
use crate::syscall::{Errno, SyscallResult};
use crate::task::process::with_current_process;

use super::pipe::{read_pipe, write_pipe};
use super::table::{CloseEvents, FileObject};
use super::{FD_CLOEXEC, MAX_FDS, O_NONBLOCK, copy_from_user};

fn nofile_limit_of(proc: &crate::task::process::Process) -> usize {
    let limit = proc.rlimits[crate::task::process::RLIMIT_NOFILE].0;
    if limit >= MAX_FDS as u64 {
        MAX_FDS
    } else {
        limit as usize
    }
}

pub(crate) fn alloc_in(
    proc: &mut crate::task::process::Process,
    object: FileObject,
    cloexec: bool,
) -> Result<usize, Errno> {
    let limit = nofile_limit_of(proc);
    proc.fds.alloc_slot(0, object, cloexec, limit)
}

pub fn current_object(fd: usize) -> Result<FileObject, Errno> {
    with_current_process(|proc| proc.fds.get(fd))
        .flatten()
        .ok_or(Errno::EBADF)
}

pub fn alloc_current(object: FileObject) -> Result<usize, Errno> {
    with_current_process(|proc| {
        let limit = nofile_limit_of(proc);
        proc.fds.alloc_with_limit(object, limit)
    })
    .ok_or(Errno::EBADF)?
}

pub fn set_cloexec_current(fd: usize, cloexec: bool) -> Result<(), Errno> {
    with_current_process(|proc| proc.fds.set_cloexec(fd, cloexec)).ok_or(Errno::EBADF)?
}

pub fn cloexec_current(fd: usize) -> Result<bool, Errno> {
    with_current_process(|proc| proc.fds.cloexec(fd)).ok_or(Errno::EBADF)?
}

pub fn set_times_current(
    fd: usize,
    atime: Option<TimeSpec>,
    mtime: Option<TimeSpec>,
) -> SyscallResult {
    let object = current_object(fd)?;
    match object {
        FileObject::File(desc) | FileObject::Dir(desc) => desc.set_times(atime, mtime)?,
        _ => {}
    }
    Ok(0)
}

pub fn close_current(fd: usize) -> SyscallResult {
    let object = with_current_process(|proc| proc.fds.close(fd))
        .flatten()
        .ok_or(Errno::EBADF)?;
    let mut events = CloseEvents::default();
    events.record(&object);
    events.wake();
    Ok(0)
}

pub fn dup_current(old: usize) -> Result<usize, Errno> {
    let object = current_object(old)?;
    with_current_process(|proc| {
        let limit = nofile_limit_of(proc);
        proc.fds.alloc_with_limit(object, limit)
    })
    .ok_or(Errno::EBADF)?
}

pub fn dup3_current(old: usize, new: usize) -> Result<usize, Errno> {
    let object = current_object(old)?;
    if old == new {
        return Ok(new);
    }
    let replaced = with_current_process(|proc| proc.fds.set(new, object)).ok_or(Errno::EBADF)??;
    if let Some(replaced) = replaced {
        let mut events = CloseEvents::default();
        events.record(&replaced);
        events.wake();
    }
    Ok(new)
}

pub fn fcntl_current(fd: usize, cmd: usize, arg: usize) -> SyscallResult {
    let object = current_object(fd)?;
    match cmd {
        0 | 1030 => {
            let cloexec = cmd == 1030;
            let new_fd = with_current_process(|proc| {
                let limit = nofile_limit_of(proc);
                proc.fds.alloc_slot(arg, object, cloexec, limit)
            })
            .ok_or(Errno::EBADF)??;
            Ok(new_fd as isize)
        }
        1 => Ok(if cloexec_current(fd)? {
            FD_CLOEXEC as isize
        } else {
            0
        }),
        2 => {
            set_cloexec_current(fd, arg & FD_CLOEXEC != 0)?;
            Ok(0)
        }
        3 => Ok(match &object {
            FileObject::File(desc) => desc.flags() as isize,
            FileObject::Socket(token) => crate::net::api::socket_fcntl_flags(*token),
            FileObject::SocketPair { flags, .. } => flags.load(Ordering::Relaxed) as isize,
            _ => 0,
        }),
        4 => {
            match &object {
                FileObject::File(desc) => desc.set_flags(arg),
                FileObject::Socket(token) => {
                    let access = crate::net::api::socket_fcntl_flags(*token) as usize & 0x3;
                    crate::net::api::socket_set_flags(*token, access | (arg & !0x3));
                }
                FileObject::SocketPair { flags, .. } => {
                    let access = flags.load(Ordering::Relaxed) & 0x3;
                    flags.store(access | (arg & !0x3), Ordering::Relaxed);
                }
                _ => {}
            }
            Ok(0)
        }
        _ => Ok(0),
    }
}

/// File mode, link count, size, inode, device path, and timestamps for `fstat`-style queries.
pub struct FdStat {
    pub mode: u32,
    pub nlink: u32,
    pub size: u64,
    pub inode: u64,
    pub source_path: Option<String>,
    pub atime: TimeSpec,
    pub mtime: TimeSpec,
    pub ctime: TimeSpec,
}

pub fn stat_current(fd: usize) -> Result<FdStat, Errno> {
    match current_object(fd)? {
        FileObject::Stdin | FileObject::Stdout | FileObject::Stderr => Ok(FdStat {
            mode: 0o020666,
            nlink: 1,
            size: 0,
            inode: 0,
            source_path: None,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        }),
        FileObject::PipeRead(_) | FileObject::PipeWrite(_) => Ok(FdStat {
            mode: 0o010600,
            nlink: 1,
            size: 0,
            inode: 0,
            source_path: None,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        }),
        FileObject::Socket(_) | FileObject::SocketPair { .. } => Ok(FdStat {
            mode: 0o140777,
            nlink: 1,
            size: 0,
            inode: 0,
            source_path: None,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        }),
        FileObject::Dir(desc) | FileObject::File(desc) => {
            let meta = desc.metadata()?;
            Ok(FdStat {
                mode: meta.mode,
                nlink: meta.nlink,
                size: meta.size,
                inode: meta.inode,
                source_path: Some(desc.source_path()),
                atime: meta.atime,
                mtime: meta.mtime,
                ctime: meta.ctime,
            })
        }
    }
}

pub fn lseek_current(fd: usize, offset: isize, whence: usize) -> SyscallResult {
    match current_object(fd)? {
        FileObject::File(desc) => desc.lseek(offset, whence),
        FileObject::Dir(desc) => Ok(desc.offset() as isize),
        _ => Err(Errno::EINVAL),
    }
}

pub fn pread_current(fd: usize, offset: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let FileObject::File(desc) = current_object(fd)? else {
        return Err(Errno::EBADF);
    };
    Ok(desc.pread(offset, addr, len)? as isize)
}

pub fn pwrite_current(fd: usize, offset: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let FileObject::File(desc) = current_object(fd)? else {
        return Err(Errno::EBADF);
    };
    Ok(desc.pwrite(offset, addr, len)? as isize)
}

pub fn ftruncate_current(fd: usize, len: usize) -> SyscallResult {
    let FileObject::File(desc) = current_object(fd)? else {
        return Err(Errno::EINVAL);
    };
    if !desc.writable() {
        return Err(Errno::EBADF);
    }
    desc.truncate(len)?;
    Ok(0)
}

pub fn read_current(fd: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let object = current_object(fd)?;
    match object {
        FileObject::Stdin => Ok(0),
        FileObject::Stdout | FileObject::Stderr | FileObject::Dir(_) | FileObject::PipeWrite(_) => {
            Err(Errno::EBADF)
        }
        FileObject::File(desc) => desc.read_at(addr, len).map(|count| count as isize),
        FileObject::PipeRead(id) => read_pipe(id, addr, len, false),
        FileObject::SocketPair { read_id, flags, .. } => read_pipe(
            read_id,
            addr,
            len,
            flags.load(Ordering::Relaxed) & O_NONBLOCK != 0,
        ),
        FileObject::Socket(token) => crate::net::api::socket_read(token, addr.as_usize(), len),
    }
}

pub fn write_current(fd: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let object = current_object(fd)?;
    match object {
        FileObject::Stdout | FileObject::Stderr => write_console(addr, len),
        FileObject::File(desc) => desc.write_at(addr, len).map(|count| count as isize),
        FileObject::PipeWrite(id) => write_pipe(id, addr, len, false),
        FileObject::SocketPair {
            write_id, flags, ..
        } => write_pipe(
            write_id,
            addr,
            len,
            flags.load(Ordering::Relaxed) & O_NONBLOCK != 0,
        ),
        FileObject::Socket(token) => crate::net::api::socket_write(token, addr.as_usize(), len),
        FileObject::Stdin | FileObject::Dir(_) | FileObject::PipeRead(_) => Err(Errno::EBADF),
    }
}

fn write_console(addr: UserAddr, len: usize) -> SyscallResult {
    let mut total = 0usize;
    let mut chunk = [0u8; 256];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_from_user(va, &mut chunk[..want])?;
        ostd::hal::console_write_bytes(&chunk[..want]);
        total += want;
    }
    crate::task::process::suppress_resched();
    Ok(total as isize)
}
