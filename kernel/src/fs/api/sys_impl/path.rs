use crate::fs::fd::{self, FileDescription, FileObject};
use crate::fs::vfs::{TimeSpec, with_vfs};
use crate::syscall::{Errno, SyscallArgs, SyscallResult, read_user_cstring};
use crate::task::process::with_current_process;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::AtomicUsize;
use ostd::mm::{MemoryAddr, UserAddr};

use super::common::{
    AT_FDCWD, copy_from_user, copy_to_user, rdev_for_path, resolve_at, write_stat, write_u32,
    write_u64,
};

const AT_EMPTY_PATH: usize = 0x1000;
const UTIME_NOW: i64 = (1 << 30) - 1;
const UTIME_OMIT: i64 = (1 << 30) - 2;
static TMPFILE_SEQ: AtomicUsize = AtomicUsize::new(1);

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct OpenFlags: usize {
        const WRONLY = 0x1;
        const ACCMODE = 0x3;
        const CREATE = 0x40;
        const TRUNC = 0x200;
        const NONBLOCK = 0x800;
        const CLOEXEC = 0x80000;
        const DIRECTORY = 0x10000;
        const TMPFILE = 0x400000;
        const _ = !0;
    }
}

enum Opened {
    File(String),
    Dir(String),
}

pub fn openat_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let flags = OpenFlags::from_bits_retain(args.args[2]);
    if flags.contains(OpenFlags::TMPFILE) && flags.contains(OpenFlags::DIRECTORY) {
        let pid = with_current_process(|proc| proc.pid).ok_or(Errno::EBADF)?;
        let seq = TMPFILE_SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        let path = alloc::format!("/tmp/.tmpfile-{pid}-{seq}");
        let created = with_vfs(|vfs| vfs.create_file(&path)).unwrap_or(false);
        if !created {
            return Err(Errno::EEXIST);
        }
        let (data, meta) = with_vfs(|vfs| vfs.unlink(&path))
            .flatten()
            .ok_or(Errno::ENOENT)?;
        let desc = FileDescription::new_file(path.clone(), true, true);
        fd::detach_path(&path, data, meta);
        if flags.contains(OpenFlags::NONBLOCK) {
            desc.set_flags(fd::O_NONBLOCK);
        }
        let fd = fd::alloc_current(FileObject::File(desc))?;
        if flags.contains(OpenFlags::CLOEXEC) {
            fd::set_cloexec_current(fd, true)?;
        }
        return Ok(fd as isize);
    }
    let canonical = resolve_at(args.args[0] as isize, &path)?;
    let access = flags & OpenFlags::ACCMODE;
    let readable = access != OpenFlags::WRONLY;
    let writable = !access.is_empty();
    let opened = with_vfs(|vfs| -> Result<Opened, Errno> {
        let meta = vfs.metadata(&canonical);
        if flags.contains(OpenFlags::DIRECTORY) {
            return match meta {
                Some(meta) if meta.mode & 0o170000 == 0o040000 => {
                    Ok(Opened::Dir(canonical.clone()))
                }
                Some(_) => Err(Errno::ENOTDIR),
                None => Err(Errno::ENOENT),
            };
        }
        if let Some(meta) = meta {
            if meta.mode & 0o170000 == 0o040000 {
                return Ok(Opened::Dir(canonical.clone()));
            }
            if flags.contains(OpenFlags::TRUNC) && !vfs.truncate(&canonical, 0) {
                return Err(Errno::ENOENT);
            }
            return Ok(Opened::File(canonical.clone()));
        }
        if flags.contains(OpenFlags::CREATE) {
            if vfs.create_file(&canonical) {
                return Ok(Opened::File(canonical.clone()));
            }
            return Err(Errno::ENOENT);
        }
        Err(Errno::ENOENT)
    })
    .ok_or(Errno::ENOENT)??;
    let object = match opened {
        Opened::File(path) => {
            let desc = FileDescription::new_file(path, readable, writable);
            if flags.contains(OpenFlags::NONBLOCK) {
                desc.set_flags(fd::O_NONBLOCK);
            }
            FileObject::File(desc)
        }
        Opened::Dir(path) => FileObject::Dir(FileDescription::new_dir(path)),
    };
    let fd = fd::alloc_current(object)?;
    if flags.contains(OpenFlags::CLOEXEC) {
        fd::set_cloexec_current(fd, true)?;
    }
    Ok(fd as isize)
}

pub fn getcwd_impl(args: &SyscallArgs) -> SyscallResult {
    let buf = UserAddr::from_usize(args.args[0]);
    let size = args.args[1];
    let cwd = with_current_process(|proc| proc.cwd.clone()).ok_or(Errno::EINVAL)?;
    let bytes = cwd.as_bytes();
    if size <= bytes.len() {
        return Err(Errno::ERANGE);
    }
    copy_to_user(buf, bytes)?;
    let nul = buf.checked_add(bytes.len()).ok_or(Errno::EFAULT)?;
    copy_to_user(nul, &[0])?;
    Ok((bytes.len() + 1) as isize)
}

pub fn chdir_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[0])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(AT_FDCWD, &path)?;
    let is_dir = with_vfs(|vfs| vfs.is_dir(&canonical)).ok_or(Errno::ENOENT)?;
    if !is_dir {
        return Err(Errno::ENOENT);
    }
    with_current_process(|proc| proc.cwd = canonical);
    Ok(0)
}

pub fn mkdirat_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(args.args[0] as isize, &path)?;
    with_vfs(|vfs| -> SyscallResult {
        if vfs.exists(&canonical) {
            return if vfs.is_dir(&canonical) {
                Ok(0)
            } else {
                Err(Errno::EEXIST)
            };
        }
        if vfs.mkdir(&canonical) {
            Ok(0)
        } else {
            Err(Errno::ENOENT)
        }
    })
    .ok_or(Errno::EINVAL)?
}

pub fn unlinkat_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(args.args[0] as isize, &path)?;
    let flags = args.args[2];
    let open = fd::has_open_path(&canonical);
    let snapshot = with_vfs(|vfs| {
        if flags & 0x200 != 0 {
            vfs.remove_dir(&canonical).then_some(None)
        } else {
            vfs.unlink(&canonical)
                .map(|(data, meta)| open.then_some((data, meta)))
        }
    })
    .flatten()
    .ok_or(Errno::ENOENT)?;
    if let Some((data, meta)) = snapshot {
        fd::detach_path(&canonical, data, meta);
    }
    Ok(0)
}

pub fn renameat_impl(args: &SyscallArgs) -> SyscallResult {
    let old_path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let new_path = read_user_cstring(UserAddr::from_usize(args.args[3])).ok_or(Errno::EFAULT)?;
    let old_canonical = resolve_at(args.args[0] as isize, &old_path)?;
    let new_canonical = resolve_at(args.args[2] as isize, &new_path)?;
    let renamed =
        with_vfs(|vfs| vfs.rename(&old_canonical, &new_canonical)).ok_or(Errno::ENOENT)?;
    if !renamed {
        return Err(Errno::ENOENT);
    }
    fd::rename_path(&old_canonical, &new_canonical);
    Ok(0)
}

pub fn renameat2_impl(args: &SyscallArgs) -> SyscallResult {
    if args.args[4] != 0 {
        return Err(Errno::EINVAL);
    }
    renameat_impl(args)
}

#[derive(Clone, Copy)]
enum TimeUpdate {
    Omit,
    Now,
    Set(TimeSpec),
}

fn read_time_update(addr: UserAddr, index: usize) -> Result<TimeUpdate, Errno> {
    let slot = addr
        .checked_add(index.checked_mul(16).ok_or(Errno::EINVAL)?)
        .ok_or(Errno::EFAULT)?;
    let mut raw = [0u8; 16];
    copy_from_user(slot, &mut raw)?;
    let sec = i64::from_le_bytes(raw[..8].try_into().unwrap());
    let nsec = i64::from_le_bytes(raw[8..].try_into().unwrap());
    match nsec {
        UTIME_NOW => Ok(TimeUpdate::Now),
        UTIME_OMIT => Ok(TimeUpdate::Omit),
        nsec if (0..1_000_000_000).contains(&nsec) => Ok(TimeUpdate::Set(TimeSpec { sec, nsec })),
        _ => Err(Errno::EINVAL),
    }
}

fn resolve_time_update(update: TimeUpdate) -> Option<TimeSpec> {
    match update {
        TimeUpdate::Omit => None,
        TimeUpdate::Now => Some(TimeSpec::now()),
        TimeUpdate::Set(time) => Some(time),
    }
}

fn read_utimens(times: usize) -> Result<(Option<TimeSpec>, Option<TimeSpec>), Errno> {
    if times == 0 {
        let now = TimeSpec::now();
        return Ok((Some(now), Some(now)));
    }
    let addr = UserAddr::from_usize(times);
    let atime = read_time_update(addr, 0)?;
    let mtime = read_time_update(addr, 1)?;
    Ok((resolve_time_update(atime), resolve_time_update(mtime)))
}

fn has_non_dir_ancestor(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if parts.len() <= 1 {
        return false;
    }
    let mut prefix = String::new();
    for part in &parts[..parts.len() - 1] {
        prefix.push('/');
        prefix.push_str(part);
        match with_vfs(|vfs| (vfs.exists(&prefix), vfs.is_dir(&prefix))) {
            Some((true, false)) => return true,
            Some((true, true)) => {}
            _ => return false,
        }
    }
    false
}

pub fn utimensat_impl(args: &SyscallArgs) -> SyscallResult {
    let path_addr = args.args[1];
    let flags = args.args[3];
    let path = if path_addr == 0 {
        None
    } else {
        Some(read_user_cstring(UserAddr::from_usize(path_addr)).ok_or(Errno::EFAULT)?)
    };
    let (atime, mtime) = read_utimens(args.args[2])?;
    let path = match path {
        None => return fd::set_times_current(args.args[0], atime, mtime),
        Some(path) if path.is_empty() => {
            if flags & AT_EMPTY_PATH == 0 {
                return Err(Errno::ENOENT);
            }
            return fd::set_times_current(args.args[0], atime, mtime);
        }
        Some(path) => path,
    };
    let canonical = resolve_at(args.args[0] as isize, &path)?;
    let exists = with_vfs(|vfs| vfs.exists(&canonical)).ok_or(Errno::ENOENT)?;
    if !exists {
        if has_non_dir_ancestor(&canonical) {
            return Err(Errno::ENOTDIR);
        }
        return Err(Errno::ENOENT);
    }
    with_vfs(|vfs| vfs.set_times(&canonical, atime, mtime));
    Ok(0)
}

pub fn faccessat_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(args.args[0] as isize, &path)?;
    let exists = with_vfs(|vfs| vfs.exists(&canonical)).ok_or(Errno::ENOENT)?;
    if exists { Ok(0) } else { Err(Errno::ENOENT) }
}

pub fn readlinkat_impl(args: &SyscallArgs) -> SyscallResult {
    let dirfd = args.args[0] as isize;
    let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(dirfd, &path)?;
    with_vfs(|vfs| vfs.metadata(&canonical))
        .flatten()
        .ok_or(Errno::ENOENT)?;
    Err(Errno::EINVAL)
}

pub fn newfstatat_impl(args: &SyscallArgs) -> SyscallResult {
    let dirfd = args.args[0] as isize;
    let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
    let addr = UserAddr::from_usize(args.args[2]);
    if path.is_empty() {
        if args.args[3] & 0x1000 == 0 {
            return Err(Errno::EINVAL);
        }
        let stat = fd::stat_current(dirfd as usize)?;
        let rdev = stat.source_path.as_deref().map_or(0, rdev_for_path);
        return write_stat(
            addr, stat.mode, stat.nlink, stat.size, stat.inode, rdev, stat.atime, stat.mtime,
            stat.ctime,
        );
    }
    let canonical = resolve_at(dirfd, &path)?;
    let meta = with_vfs(|vfs| vfs.metadata(&canonical))
        .flatten()
        .ok_or(Errno::ENOENT)?;
    write_stat(
        addr,
        meta.mode,
        meta.nlink,
        meta.size,
        meta.inode,
        rdev_for_path(&canonical),
        meta.atime,
        meta.mtime,
        meta.ctime,
    )
}

pub fn statx_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let path_addr = UserAddr::from_usize(args.args[1]);
    let flags = args.args[2];
    let buf_addr = UserAddr::from_usize(args.args[4]);
    let path = read_user_cstring(path_addr).ok_or(Errno::EFAULT)?;
    let (mode, nlink, size, inode, atime, mtime, ctime, rdev) = if flags & AT_EMPTY_PATH != 0
        && path.is_empty()
    {
        let stat = fd::stat_current(fd)?;
        let rdev = stat.source_path.as_deref().map_or(0, rdev_for_path);
        (
            stat.mode, stat.nlink, stat.size, stat.inode, stat.atime, stat.mtime, stat.ctime, rdev,
        )
    } else {
        let canonical = resolve_at(fd as isize, &path)?;
        let meta = with_vfs(|vfs| vfs.metadata(&canonical))
            .flatten()
            .ok_or(Errno::ENOENT)?;
        (
            meta.mode,
            meta.nlink,
            meta.size,
            meta.inode,
            meta.atime,
            meta.mtime,
            meta.ctime,
            rdev_for_path(&canonical),
        )
    };
    let mut buf = [0u8; 256];
    write_u32(&mut buf, 0, 0x7ff);
    write_u32(&mut buf, 4, 4096);
    write_u32(&mut buf, 16, nlink);
    write_u32(&mut buf, 20, 0);
    write_u32(&mut buf, 24, 0);
    buf[28..30].copy_from_slice(&(mode as u16).to_le_bytes());
    write_u64(&mut buf, 32, inode);
    write_u64(&mut buf, 40, size);
    write_u64(&mut buf, 48, size.div_ceil(512));
    write_u64(&mut buf, 64, atime.sec as u64);
    write_u32(&mut buf, 72, atime.nsec as u32);
    write_u64(&mut buf, 96, ctime.sec as u64);
    write_u32(&mut buf, 104, ctime.nsec as u32);
    write_u64(&mut buf, 112, mtime.sec as u64);
    write_u32(&mut buf, 120, mtime.nsec as u32);
    write_u32(&mut buf, 128, (rdev >> 8) as u32);
    write_u32(&mut buf, 132, (rdev & 0xff) as u32);
    write_u32(&mut buf, 136, 0);
    write_u32(&mut buf, 140, 0);
    copy_to_user(buf_addr, &buf)?;
    Ok(0)
}
