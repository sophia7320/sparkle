use crate::fs::fd::{self, FileObject};
use crate::fs::vfs::with_vfs;
use crate::syscall::{Errno, SyscallArgs, SyscallResult, read_user_cstring};
use crate::task::process::with_current_process;
use alloc::string::ToString;
use alloc::sync::Arc;
use alloc::vec;
use core::sync::atomic::AtomicUsize;
use ostd::mm::{PAGE_SIZE, UserAddr};

use super::common::{AT_FDCWD, copy_to_user, resolve_at, write_u64};

pub fn pipe2_impl(args: &SyscallArgs) -> SyscallResult {
    let addr = UserAddr::from_usize(args.args[0]);
    let cloexec = args.args[1] & fd::O_CLOEXEC != 0;
    let id = with_vfs(|vfs| vfs.create_pipe()).ok_or(Errno::ENOMEM)?;
    let (read_fd, write_fd) = with_current_process(|proc| -> Result<(usize, usize), Errno> {
        let read_fd = fd::alloc_in(proc, FileObject::PipeRead(id), cloexec)?;
        let write_fd = match fd::alloc_in(proc, FileObject::PipeWrite(id), cloexec) {
            Ok(fd) => fd,
            Err(err) => {
                let _ = proc.fds.close(read_fd);
                return Err(err);
            }
        };
        Ok((read_fd, write_fd))
    })
    .ok_or(Errno::ENOMEM)??;
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&(read_fd as u32).to_le_bytes());
    bytes[4..].copy_from_slice(&(write_fd as u32).to_le_bytes());
    copy_to_user(addr, &bytes)?;
    Ok(0)
}

pub fn socket_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = crate::net::api::dispatch(198, args).ok_or(Errno::ENOSYS)??;
    let fd = fd as usize;
    let socket_type = args.args[1];
    if socket_type & fd::SOCK_CLOEXEC != 0 {
        fd::set_cloexec_current(fd, true)?;
    }
    if socket_type & fd::SOCK_NONBLOCK != 0 {
        if let FileObject::Socket(token) = fd::current_object(fd)? {
            let flags = crate::net::api::socket_fcntl_flags(token) as usize;
            crate::net::api::socket_set_flags(token, flags | fd::O_NONBLOCK);
        }
    }
    Ok(fd as isize)
}

pub fn socketpair_impl(args: &SyscallArgs) -> SyscallResult {
    let domain = args.args[0];
    let socket_type = args.args[1];
    let protocol = args.args[2];
    let addr = UserAddr::from_usize(args.args[3]);
    if domain != 1 {
        return Err(Errno::EAFNOSUPPORT);
    }
    if socket_type & 0xff != 1 {
        return Err(Errno::EOPNOTSUPP);
    }
    if protocol != 0 {
        return Err(Errno::EPROTONOSUPPORT);
    }
    let cloexec = socket_type & fd::SOCK_CLOEXEC != 0;
    let initial_flags = 2 | if socket_type & fd::SOCK_NONBLOCK != 0 {
        fd::O_NONBLOCK
    } else {
        0
    };
    let (queue_a, queue_b) =
        with_vfs(|vfs| (vfs.create_pipe(), vfs.create_pipe())).ok_or(Errno::ENOMEM)?;
    let (fd_a, fd_b) = with_current_process(|proc| -> Result<(usize, usize), Errno> {
        let fd_a = fd::alloc_in(
            proc,
            FileObject::SocketPair {
                read_id: queue_a,
                write_id: queue_b,
                flags: Arc::new(AtomicUsize::new(initial_flags)),
            },
            cloexec,
        )?;
        let fd_b = match fd::alloc_in(
            proc,
            FileObject::SocketPair {
                read_id: queue_b,
                write_id: queue_a,
                flags: Arc::new(AtomicUsize::new(initial_flags)),
            },
            cloexec,
        ) {
            Ok(fd) => fd,
            Err(err) => {
                let _ = proc.fds.close(fd_a);
                return Err(err);
            }
        };
        Ok((fd_a, fd_b))
    })
    .ok_or(Errno::ENOMEM)??;
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&(fd_a as u32).to_le_bytes());
    bytes[4..].copy_from_slice(&(fd_b as u32).to_le_bytes());
    copy_to_user(addr, &bytes)?;
    Ok(0)
}

fn write_statfs(addr: UserAddr) -> SyscallResult {
    let mut buf = [0u8; 120];
    write_u64(&mut buf, 0, 0xef53);
    write_u64(&mut buf, 8, PAGE_SIZE as u64);
    write_u64(&mut buf, 16, 8192);
    write_u64(&mut buf, 24, 4096);
    write_u64(&mut buf, 32, 4096);
    write_u64(&mut buf, 40, 1024);
    write_u64(&mut buf, 48, 1024);
    write_u64(&mut buf, 64, 255);
    write_u64(&mut buf, 72, PAGE_SIZE as u64);
    copy_to_user(addr, &buf)?;
    Ok(0)
}

pub fn statfs_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[0])).ok_or(Errno::EFAULT)?;
    let addr = UserAddr::from_usize(args.args[1]);
    let cwd = with_current_process(|proc| proc.cwd.clone()).ok_or(Errno::EBADF)?;
    let canonical = crate::fs::vfs::normalize(&cwd, &path);
    if !with_vfs(|vfs| vfs.exists(&canonical)).ok_or(Errno::ENOENT)? {
        return Err(Errno::ENOENT);
    }
    write_statfs(addr)
}

pub fn fstatfs_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let _ = fd::current_object(fd)?;
    write_statfs(addr)
}

fn write_user_bytes(buffers: &mut [&mut [u8]], pos: usize, data: &[u8]) -> bool {
    let mut written = 0usize;
    buffers
        .iter_mut()
        .flat_map(|buffer| buffer.iter_mut())
        .skip(pos)
        .zip(data.iter())
        .for_each(|(dst, src)| {
            *dst = *src;
            written += 1;
        });
    written == data.len()
}

fn zero_user_bytes(buffers: &mut [&mut [u8]], pos: usize, len: usize) -> bool {
    let mut zeroed = 0usize;
    buffers
        .iter_mut()
        .flat_map(|buffer| buffer.iter_mut())
        .skip(pos)
        .take(len)
        .for_each(|byte| {
            *byte = 0;
            zeroed += 1;
        });
    zeroed == len
}

fn dirent_record_len(name: &str) -> usize {
    (19 + name.len() + 1 + 7) & !7
}

fn write_dirent(
    buffers: &mut [&mut [u8]],
    start: usize,
    index: usize,
    name: &str,
    is_dir: bool,
) -> bool {
    let record_len = dirent_record_len(name);
    if !zero_user_bytes(buffers, start, record_len) {
        return false;
    }
    write_user_bytes(buffers, start, &((index + 1) as u64).to_le_bytes())
        && write_user_bytes(buffers, start + 8, &0i64.to_le_bytes())
        && write_user_bytes(buffers, start + 16, &(record_len as u16).to_le_bytes())
        && write_user_bytes(buffers, start + 18, &[if is_dir { 4 } else { 8 }])
        && write_user_bytes(buffers, start + 19, name.as_bytes())
}

pub fn getdents64_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let len = args.args[2];
    let object = fd::current_object(fd)?;
    let FileObject::Dir(desc) = object else {
        return Err(Errno::EBADF);
    };
    let path = desc.path().ok_or(Errno::EBADF)?;
    let offset = desc.offset();
    let entries = with_vfs(|vfs| vfs.list_dir(&path))
        .flatten()
        .ok_or(Errno::ENOENT)?;
    let mut all = vec![(".".to_string(), true), ("..".to_string(), true)];
    all.extend(entries);
    let mut write_len = 0usize;
    let mut consumed = 0usize;
    for (name, _) in all.iter().skip(offset) {
        let record_len = dirent_record_len(name);
        if write_len + record_len > len {
            break;
        }
        write_len += record_len;
        consumed += 1;
    }
    if consumed == 0 {
        return Ok(0);
    }
    let used = with_current_process(|proc| -> Result<usize, Errno> {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space
            .with_user_write(addr, write_len, |buffers| -> Result<usize, Errno> {
                let mut used = 0usize;
                for (index, (name, is_dir)) in all.iter().enumerate().skip(offset).take(consumed) {
                    let record_len = dirent_record_len(name);
                    if !write_dirent(buffers, used, index, name, *is_dir) {
                        return Err(Errno::EFAULT);
                    }
                    used += record_len;
                }
                Ok(used)
            })
            .ok_or(Errno::EFAULT)?
    })
    .ok_or(Errno::EFAULT)??;
    desc.advance(consumed);
    Ok(used as isize)
}

pub fn mount_impl(args: &SyscallArgs) -> SyscallResult {
    let _special = read_user_cstring(UserAddr::from_usize(args.args[0])).ok_or(Errno::EFAULT)?;
    let dir = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let _fstype = read_user_cstring(UserAddr::from_usize(args.args[2])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(AT_FDCWD, &dir)?;
    if with_vfs(|vfs| vfs.is_dir(&canonical)).ok_or(Errno::ENOENT)? {
        Ok(0)
    } else {
        Err(Errno::ENOENT)
    }
}

pub fn umount2_impl(args: &SyscallArgs) -> SyscallResult {
    let target = read_user_cstring(UserAddr::from_usize(args.args[0])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(AT_FDCWD, &target)?;
    if with_vfs(|vfs| vfs.is_dir(&canonical)).ok_or(Errno::ENOENT)? {
        Ok(0)
    } else {
        Err(Errno::ENOENT)
    }
}
