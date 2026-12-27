use crate::fs::fd::FileObject;
use crate::fs::vfs::{TimeSpec, normalize};
use crate::syscall::{Errno, SyscallResult};
use crate::task::process::with_current_process;
use alloc::string::String;
use ostd::mm::UserAddr;

pub const AT_FDCWD: isize = -100;

pub fn resolve_at(dirfd: isize, path: &str) -> Result<String, Errno> {
    let base = if dirfd == AT_FDCWD || path.starts_with('/') {
        with_current_process(|proc| proc.cwd.clone()).ok_or(Errno::EBADF)?
    } else {
        let fd = usize::try_from(dirfd).map_err(|_| Errno::EBADF)?;
        let object = with_current_process(|proc| proc.fds.get(fd))
            .ok_or(Errno::EBADF)?
            .ok_or(Errno::ENOTDIR)?;
        match object {
            FileObject::Dir(desc) => desc.path().ok_or(Errno::ENOTDIR)?,
            _ => return Err(Errno::ENOTDIR),
        }
    };
    Ok(normalize(&base, path))
}

pub fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno> {
    crate::mm::copy_to_user(addr, data)
}

pub fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno> {
    crate::mm::copy_from_user(addr, data)
}

pub fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
    if let Some(slot) = buf.get_mut(offset..offset + 8) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

pub fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
    if let Some(slot) = buf.get_mut(offset..offset + 4) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

pub fn rdev_for_path(path: &str) -> u64 {
    let (major, minor) = match path {
        "/dev/null" => (1u64, 3u64),
        "/dev/zero" => (1, 5),
        "/dev/random" => (1, 8),
        "/dev/urandom" => (1, 9),
        "/dev/tty" => (5, 0),
        "/dev/console" => (5, 1),
        "/dev/rtc" | "/dev/rtc0" | "/dev/misc/rtc" => (254, 0),
        _ => return 0,
    };
    (major << 8) | minor
}

pub fn write_time(buf: &mut [u8], offset: usize, time: TimeSpec) {
    write_u64(buf, offset, time.sec as u64);
    write_u64(buf, offset + 8, time.nsec as u64);
}

pub fn write_stat(
    addr: UserAddr,
    mode: u32,
    nlink: u32,
    size: u64,
    inode: u64,
    rdev: u64,
    atime: TimeSpec,
    mtime: TimeSpec,
    ctime: TimeSpec,
) -> SyscallResult {
    let mut buf = [0u8; 128];
    write_u64(&mut buf, 0, 1);
    write_u64(&mut buf, 8, inode);
    write_u32(&mut buf, 16, mode);
    write_u32(&mut buf, 20, nlink);
    write_u64(&mut buf, 32, rdev);
    write_u64(&mut buf, 48, size);
    write_u32(&mut buf, 56, 4096);
    write_u64(&mut buf, 64, size.div_ceil(512));
    write_time(&mut buf, 72, atime);
    write_time(&mut buf, 88, mtime);
    write_time(&mut buf, 104, ctime);
    copy_to_user(addr, &buf)?;
    Ok(0)
}
