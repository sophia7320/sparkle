use crate::fs::fd::{self, FileObject};
use crate::fs::vfs::with_vfs;
use crate::syscall::{Errno, SyscallArgs, SyscallResult, read_user_cstring};
use ostd::mm::UserAddr;

use super::common::{AT_FDCWD, copy_to_user, rdev_for_path, resolve_at, write_stat};

pub fn close_impl(args: &SyscallArgs) -> SyscallResult {
    fd::close_current(args.args[0])
}

pub fn dup_impl(args: &SyscallArgs) -> SyscallResult {
    let new_fd = fd::dup_current(args.args[0])?;
    Ok(new_fd as isize)
}

pub fn dup3_impl(args: &SyscallArgs) -> SyscallResult {
    let new_fd = fd::dup3_current(args.args[0], args.args[1])?;
    if args.args[2] & fd::O_CLOEXEC != 0 {
        fd::set_cloexec_current(new_fd, true)?;
    }
    Ok(new_fd as isize)
}

pub fn read_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let len = args.args[2];
    fd::read_current(fd, addr, len)
}

pub fn write_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let len = args.args[2];
    fd::write_current(fd, addr, len)
}

pub fn fstat_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let stat = fd::stat_current(fd)?;
    let rdev = stat.source_path.as_deref().map_or(0, rdev_for_path);
    write_stat(
        addr, stat.mode, stat.nlink, stat.size, stat.inode, rdev, stat.atime, stat.mtime,
        stat.ctime,
    )
}

pub fn fcntl_impl(args: &SyscallArgs) -> SyscallResult {
    fd::fcntl_current(args.args[0], args.args[1], args.args[2])
}

pub fn pread64_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let len = args.args[2];
    let offset = args.args[3];
    fd::pread_current(fd, offset, addr, len)
}

pub fn pwrite64_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = UserAddr::from_usize(args.args[1]);
    let len = args.args[2];
    let offset = args.args[3];
    fd::pwrite_current(fd, offset, addr, len)
}

pub fn fsync_impl(args: &SyscallArgs) -> SyscallResult {
    let _ = fd::current_object(args.args[0])?;
    Ok(0)
}

pub fn truncate_impl(args: &SyscallArgs) -> SyscallResult {
    let path = read_user_cstring(UserAddr::from_usize(args.args[0])).ok_or(Errno::EFAULT)?;
    let canonical = resolve_at(AT_FDCWD, &path)?;
    let len = args.args[1];
    let truncated = with_vfs(|vfs| vfs.truncate(&canonical, len)).ok_or(Errno::ENOENT)?;
    if truncated { Ok(0) } else { Err(Errno::EINVAL) }
}

pub fn ftruncate_impl(args: &SyscallArgs) -> SyscallResult {
    fd::ftruncate_current(args.args[0], args.args[1])
}

pub fn lseek_impl(args: &SyscallArgs) -> SyscallResult {
    fd::lseek_current(args.args[0], args.args[1] as isize, args.args[2])
}

pub fn ioctl_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let request = args.args[1];
    let user_arg = UserAddr::from_usize(args.args[2]);
    let object = fd::current_object(fd)?;
    let FileObject::File(desc) = object else {
        return Err(Errno::ENOTTY);
    };
    let path = desc.source_path();
    let is_rtc = matches!(path.as_str(), "/dev/rtc" | "/dev/rtc0" | "/dev/misc/rtc");
    if !is_rtc {
        return Err(Errno::ENOTTY);
    }
    const RTC_RD_TIME: usize = 0x8024_7009;
    const RTC_SET_TIME: usize = 0x4024_700a;
    if request == RTC_SET_TIME {
        return Ok(0);
    }
    if request != RTC_RD_TIME {
        return Ok(0);
    }
    if user_arg.as_usize() == 0 {
        return Err(Errno::EFAULT);
    }
    let seconds = (ostd::hal::current_time_us() / 1_000_000) as i32;
    let mut time = [0u8; 36];
    let fields = [
        seconds % 60,
        (seconds / 60) % 60,
        (seconds / 3600) % 24,
        seconds / 86400 + 1,
        0,
        70,
        4,
        0,
        0,
    ];
    for (index, value) in fields.iter().enumerate() {
        time[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    copy_to_user(user_arg, &time)?;
    Ok(0)
}
