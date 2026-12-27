use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{Errno, SyscallArgs, SyscallResult};

    #[syscall(GetCwd, 17)]
    pub fn sys_getcwd(args: &SyscallArgs) -> SyscallResult {
        super::getcwd_impl(args)
    }

    #[syscall(Dup, 23)]
    pub fn sys_dup(args: &SyscallArgs) -> SyscallResult {
        super::dup_impl(args)
    }

    #[syscall(Dup3, 24)]
    pub fn sys_dup3(args: &SyscallArgs) -> SyscallResult {
        super::dup3_impl(args)
    }

    #[syscall(MkdirAt, 34)]
    pub fn sys_mkdirat(args: &SyscallArgs) -> SyscallResult {
        super::mkdirat_impl(args)
    }

    #[syscall(UnlinkAt, 35)]
    pub fn sys_unlinkat(args: &SyscallArgs) -> SyscallResult {
        super::unlinkat_impl(args)
    }

    #[syscall(RenameAt, 38)]
    pub fn sys_renameat(args: &SyscallArgs) -> SyscallResult {
        super::renameat_impl(args)
    }

    #[syscall(RenameAt2, 276)]
    pub fn sys_renameat2(args: &SyscallArgs) -> SyscallResult {
        super::renameat2_impl(args)
    }

    #[syscall(UtimensAt, 88)]
    pub fn sys_utimensat(args: &SyscallArgs) -> SyscallResult {
        super::utimensat_impl(args)
    }

    #[syscall(FaccessAt, 48)]
    pub fn sys_faccessat(args: &SyscallArgs) -> SyscallResult {
        super::faccessat_impl(args)
    }

    #[syscall(FaccessAt2, 439)]
    pub fn sys_faccessat2(args: &SyscallArgs) -> SyscallResult {
        super::faccessat_impl(args)
    }

    #[syscall(Ioctl, 29)]
    pub fn sys_ioctl(args: &SyscallArgs) -> SyscallResult {
        super::ioctl_impl(args)
    }

    #[syscall(Statfs, 43)]
    pub fn sys_statfs(args: &SyscallArgs) -> SyscallResult {
        super::statfs_impl(args)
    }

    #[syscall(Fstatfs, 44)]
    pub fn sys_fstatfs(args: &SyscallArgs) -> SyscallResult {
        super::fstatfs_impl(args)
    }

    #[syscall(Umount2, 39)]
    pub fn sys_umount2(args: &SyscallArgs) -> SyscallResult {
        super::umount2_impl(args)
    }

    #[syscall(Mount, 40)]
    pub fn sys_mount(args: &SyscallArgs) -> SyscallResult {
        super::mount_impl(args)
    }

    #[syscall(Chdir, 49)]
    pub fn sys_chdir(args: &SyscallArgs) -> SyscallResult {
        super::chdir_impl(args)
    }

    #[syscall(OpenAt, 56)]
    pub fn sys_openat(args: &SyscallArgs) -> SyscallResult {
        super::openat_impl(args)
    }

    #[syscall(Close, 57)]
    pub fn sys_close(args: &SyscallArgs) -> SyscallResult {
        super::close_impl(args)
    }

    #[syscall(Pipe2, 59)]
    pub fn sys_pipe2(args: &SyscallArgs) -> SyscallResult {
        super::pipe2_impl(args)
    }

    #[syscall(Socket, 198)]
    pub fn sys_socket(args: &SyscallArgs) -> SyscallResult {
        super::socket_impl(args)
    }

    #[syscall(SocketPair, 199)]
    pub fn sys_socketpair(args: &SyscallArgs) -> SyscallResult {
        super::socketpair_impl(args)
    }

    #[syscall(GetDents64, 61)]
    pub fn sys_getdents64(args: &SyscallArgs) -> SyscallResult {
        super::getdents64_impl(args)
    }

    #[syscall(Read, 63)]
    pub fn sys_read(args: &SyscallArgs) -> SyscallResult {
        super::read_impl(args)
    }

    #[syscall(Write, 64)]
    pub fn sys_write(args: &SyscallArgs) -> SyscallResult {
        super::write_impl(args)
    }
    #[syscall(Truncate, 45)]
    pub fn sys_truncate(args: &SyscallArgs) -> SyscallResult {
        super::truncate_impl(args)
    }

    #[syscall(Ftruncate, 46)]
    pub fn sys_ftruncate(args: &SyscallArgs) -> SyscallResult {
        super::ftruncate_impl(args)
    }

    #[syscall(Pread64, 67)]
    pub fn sys_pread64(args: &SyscallArgs) -> SyscallResult {
        super::pread64_impl(args)
    }

    #[syscall(Pwrite64, 68)]
    pub fn sys_pwrite64(args: &SyscallArgs) -> SyscallResult {
        super::pwrite64_impl(args)
    }

    #[syscall(Fsync, 82)]
    pub fn sys_fsync(args: &SyscallArgs) -> SyscallResult {
        super::fsync_impl(args)
    }

    #[syscall(Fdatasync, 83)]
    pub fn sys_fdatasync(args: &SyscallArgs) -> SyscallResult {
        super::fsync_impl(args)
    }

    #[syscall(Readv, 65)]
    pub fn sys_readv(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let iov_addr = ostd::mm::UserAddr::from_usize(args.args[1]);
        let count = args.args[2];
        if count > 1024 {
            return Err(Errno::EINVAL);
        }
        let mut total = 0isize;
        for index in 0..count {
            let mut raw = [0u8; 16];
            let slot = ostd::mm::MemoryAddr::checked_add(
                iov_addr,
                index.checked_mul(16).ok_or(Errno::EINVAL)?,
            )
            .ok_or(Errno::EFAULT)?;
            crate::mm::copy_from_user(slot, &mut raw)?;
            let base = u64::from_le_bytes(raw[..8].try_into().unwrap()) as usize;
            let len = u64::from_le_bytes(raw[8..].try_into().unwrap()) as usize;
            if len == 0 {
                continue;
            }
            let sub_args = SyscallArgs {
                args: [fd, base, len, 0, 0, 0],
            };
            let read = super::read_impl(&sub_args)?;
            total += read;
            if read <= 0 || (read as usize) < len {
                break;
            }
        }
        Ok(total)
    }

    #[syscall(Writev, 66)]
    pub fn sys_writev(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let iov_addr = ostd::mm::UserAddr::from_usize(args.args[1]);
        let count = args.args[2];
        if count > 1024 {
            return Err(Errno::EINVAL);
        }
        let mut total = 0isize;
        for index in 0..count {
            let mut raw = [0u8; 16];
            let slot = ostd::mm::MemoryAddr::checked_add(
                iov_addr,
                index.checked_mul(16).ok_or(Errno::EINVAL)?,
            )
            .ok_or(Errno::EFAULT)?;
            crate::mm::copy_from_user(slot, &mut raw)?;
            let base = u64::from_le_bytes(raw[..8].try_into().unwrap()) as usize;
            let len = u64::from_le_bytes(raw[8..].try_into().unwrap()) as usize;
            if len == 0 {
                continue;
            }
            let sub_args = SyscallArgs {
                args: [fd, base, len, 0, 0, 0],
            };
            total += super::write_impl(&sub_args)?;
        }
        Ok(total)
    }

    #[syscall(Fstat, 80)]
    pub fn sys_fstat(args: &SyscallArgs) -> SyscallResult {
        super::fstat_impl(args)
    }

    #[syscall(Fcntl, 25)]
    pub fn sys_fcntl(args: &SyscallArgs) -> SyscallResult {
        super::fcntl_impl(args)
    }

    #[syscall(Lseek, 62)]
    pub fn sys_lseek(args: &SyscallArgs) -> SyscallResult {
        super::lseek_impl(args)
    }

    #[syscall(NewFstatat, 79)]
    pub fn sys_newfstatat(args: &SyscallArgs) -> SyscallResult {
        super::newfstatat_impl(args)
    }

    #[syscall(Readlinkat, 78)]
    pub fn sys_readlinkat(args: &SyscallArgs) -> SyscallResult {
        super::readlinkat_impl(args)
    }

    #[syscall(Pselect6, 72)]
    pub fn sys_pselect6(args: &SyscallArgs) -> SyscallResult {
        super::pselect6_impl(args)
    }

    #[syscall(Ppoll, 73)]
    pub fn sys_ppoll(args: &SyscallArgs) -> SyscallResult {
        super::ppoll_impl(args)
    }

    #[syscall(Statx, 291)]
    pub fn sys_statx(args: &SyscallArgs) -> SyscallResult {
        super::statx_impl(args)
    }

    #[syscall(Msync, 227)]
    pub fn sys_msync(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }
}

pub use handlers::*;

mod sys_impl {
    use crate::fs::fd::{self, FileDescription, FileObject, POLLNVAL};
    use crate::fs::vfs::{TimeSpec, normalize, with_vfs};
    use crate::syscall::{Errno, SyscallArgs, SyscallResult, read_user_cstring};
    use crate::task::process::with_current_process;
    use alloc::string::{String, ToString};
    use alloc::sync::Arc;
    use alloc::vec;
    use alloc::vec::Vec;
    use core::sync::atomic::AtomicUsize;
    use ostd::mm::{MemoryAddr, PAGE_SIZE, UserAddr};

    const AT_FDCWD: isize = -100;
    const AT_EMPTY_PATH: usize = 0x1000;
    const UTIME_NOW: i64 = (1 << 30) - 1;
    const UTIME_OMIT: i64 = (1 << 30) - 2;
    static TMPFILE_SEQ: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);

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

    fn resolve_at(dirfd: isize, path: &str) -> Result<String, Errno> {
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

    fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno> {
        crate::mm::copy_to_user(addr, data)
    }

    fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno> {
        crate::mm::copy_from_user(addr, data)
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

    fn write_u64(buf: &mut [u8], offset: usize, value: u64) {
        if let Some(slot) = buf.get_mut(offset..offset + 8) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }

    fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
        if let Some(slot) = buf.get_mut(offset..offset + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }

    fn rdev_for_path(path: &str) -> u64 {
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

    fn write_time(buf: &mut [u8], offset: usize, time: TimeSpec) {
        write_u64(buf, offset, time.sec as u64);
        write_u64(buf, offset + 8, time.nsec as u64);
    }

    fn write_stat(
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
        let (mode, nlink, size, inode, atime, mtime, ctime, rdev) =
            if flags & AT_EMPTY_PATH != 0 && path.is_empty() {
                let stat = fd::stat_current(fd)?;
                let rdev = stat.source_path.as_deref().map_or(0, rdev_for_path);
                (
                    stat.mode, stat.nlink, stat.size, stat.inode, stat.atime, stat.mtime,
                    stat.ctime, rdev,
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

    fn timespec_to_ms(addr: usize) -> Result<Option<u64>, Errno> {
        if addr == 0 {
            return Ok(None);
        }
        let mut raw = [0u8; 16];
        copy_from_user(UserAddr::from_usize(addr), &mut raw)?;
        let sec = i64::from_le_bytes(raw[..8].try_into().unwrap());
        let nsec = i64::from_le_bytes(raw[8..].try_into().unwrap());
        if sec < 0 || nsec < 0 || nsec >= 1_000_000_000 {
            return Err(Errno::EINVAL);
        }
        Ok(Some(
            (sec as u64)
                .saturating_mul(1000)
                .saturating_add((nsec as u64).div_ceil(1_000_000)),
        ))
    }

    fn read_fdset(ptr: usize, words: usize) -> Result<Vec<u64>, Errno> {
        let mut bits = vec![0u64; words];
        if ptr == 0 || words == 0 {
            return Ok(bits);
        }
        let mut raw = vec![0u8; words * 8];
        copy_from_user(UserAddr::from_usize(ptr), &mut raw)?;
        for (index, word) in bits.iter_mut().enumerate() {
            *word = u64::from_le_bytes(raw[index * 8..index * 8 + 8].try_into().unwrap());
        }
        Ok(bits)
    }

    fn write_fdset(ptr: usize, bits: &[u64], words: usize) -> Result<(), Errno> {
        if ptr == 0 || words == 0 {
            return Ok(());
        }
        let mut raw = vec![0u8; words * 8];
        for (index, word) in bits.iter().enumerate().take(words) {
            raw[index * 8..index * 8 + 8].copy_from_slice(&word.to_le_bytes());
        }
        copy_to_user(UserAddr::from_usize(ptr), &raw)
    }

    pub fn pselect6_impl(args: &SyscallArgs) -> SyscallResult {
        let nfds = args.args[0];
        if nfds > 4096 {
            return Err(Errno::EINVAL);
        }
        let read_ptr = args.args[1];
        let write_ptr = args.args[2];
        let except_ptr = args.args[3];
        let timeout = timespec_to_ms(args.args[4])?;
        let words = nfds.div_ceil(64);
        let read_bits = if read_ptr != 0 {
            read_fdset(read_ptr, words)?
        } else {
            vec![0u64; words]
        };
        let write_bits = if write_ptr != 0 {
            read_fdset(write_ptr, words)?
        } else {
            vec![0u64; words]
        };
        let _pid = crate::task::process::current_pid_value().ok_or(Errno::EINVAL)?;
        let now = ostd::hal::current_time_ms();
        let active = crate::task::process::poll_wait_active();
        let deadline = if active {
            let stored = crate::task::process::poll_wait_deadline_ms();
            (stored != 0).then_some(stored)
        } else {
            timeout.map(|ms| now.saturating_add(ms))
        };
        let infos = with_current_process(|proc| proc.fds.snapshot(nfds))
            .unwrap_or_else(|| vec![None; nfds]);
        let mut read_out = vec![0u64; words];
        let mut write_out = vec![0u64; words];
        let mut ready = 0usize;
        for fd in 0..nfds {
            let word = fd / 64;
            let bit = 1u64 << (fd % 64);
            let want_read = read_ptr != 0 && read_bits[word] & bit != 0;
            let want_write = write_ptr != 0 && write_bits[word] & bit != 0;
            if !want_read && !want_write {
                continue;
            }
            let (read_ready, write_ready) = match &infos[fd] {
                Some(object) => fd::select_ready(object, want_read, want_write),
                None => (false, false),
            };
            if read_ready {
                read_out[word] |= bit;
            }
            if write_ready {
                write_out[word] |= bit;
            }
            if read_ready || write_ready {
                ready += 1;
            }
        }
        let expired = deadline.is_some_and(|deadline| now >= deadline);
        if ready > 0 || expired || timeout == Some(0) {
            if active {
                crate::task::process::clear_poll_wait();
            }
            if read_ptr != 0 {
                write_fdset(read_ptr, &read_out, words)?;
            }
            if write_ptr != 0 {
                write_fdset(write_ptr, &write_out, words)?;
            }
            if except_ptr != 0 {
                write_fdset(except_ptr, &vec![0u64; words], words)?;
            }
            return Ok(ready as isize);
        }
        if !active {
            crate::task::process::begin_poll_wait(deadline.unwrap_or(0));
        }
        crate::task::process::block_retry_until(deadline.unwrap_or(0))
    }

    pub fn ppoll_impl(args: &SyscallArgs) -> SyscallResult {
        let fds_addr = UserAddr::from_usize(args.args[0]);
        let nfds = args.args[1];
        if nfds > 4096 {
            return Err(Errno::EINVAL);
        }
        let timeout_ms = timespec_to_ms(args.args[2])?;
        let active = crate::task::process::poll_wait_active();
        let now_ms = ostd::hal::current_time_ms();
        let deadline_ms = if active {
            crate::task::process::poll_wait_deadline_ms()
        } else {
            match timeout_ms {
                Some(ms) => now_ms.saturating_add(ms),
                None => 0,
            }
        };
        let bytes = nfds.checked_mul(8).ok_or(Errno::EINVAL)?;
        let mut raw_buf = Vec::new();
        raw_buf
            .try_reserve_exact(bytes)
            .map_err(|_| Errno::ENOMEM)?;
        raw_buf.resize(bytes, 0u8);
        if bytes != 0 {
            copy_from_user(fds_addr, &mut raw_buf)?;
        }
        let mut entries: Vec<(i32, u16)> = Vec::new();
        entries.try_reserve_exact(nfds).map_err(|_| Errno::ENOMEM)?;
        for index in 0..nfds {
            let offset = index * 8;
            let fd = i32::from_le_bytes(raw_buf[offset..offset + 4].try_into().unwrap());
            let events = u16::from_le_bytes(raw_buf[offset + 4..offset + 6].try_into().unwrap());
            entries.push((fd, events));
        }
        let max_fd = entries
            .iter()
            .filter(|(fd, _)| *fd >= 0)
            .map(|(fd, _)| (*fd as usize + 1).min(fd::MAX_FDS))
            .max()
            .unwrap_or(0);
        let snapshot = if max_fd == 0 {
            Vec::new()
        } else {
            with_current_process(|proc| proc.fds.snapshot(max_fd)).unwrap_or_default()
        };
        let mut ready = 0isize;
        for (index, (fd, events)) in entries.iter().enumerate() {
            let revents = if *fd < 0 {
                0u16
            } else {
                match snapshot.get(*fd as usize).and_then(Option::as_ref) {
                    Some(object) => fd::poll_revents(object, *events),
                    None => POLLNVAL,
                }
            };
            let offset = index * 8;
            raw_buf[offset + 6..offset + 8].copy_from_slice(&revents.to_le_bytes());
            if revents != 0 {
                ready += 1;
            }
        }
        let expired = deadline_ms != 0 && now_ms >= deadline_ms;
        if ready > 0 || expired {
            if active {
                crate::task::process::clear_poll_wait();
            }
            if bytes != 0 {
                copy_to_user(fds_addr, &raw_buf)?;
            }
            return Ok(ready);
        }
        if !active {
            crate::task::process::begin_poll_wait(deadline_ms);
        }
        if crate::task::process::block_waiting_poll() {
            Ok(0)
        } else {
            Err(Errno::EINVAL)
        }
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
        let old_path =
            read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
        let new_path =
            read_user_cstring(UserAddr::from_usize(args.args[3])).ok_or(Errno::EFAULT)?;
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
            nsec if (0..1_000_000_000).contains(&nsec) => {
                Ok(TimeUpdate::Set(TimeSpec { sec, nsec }))
            }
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
                    for (index, (name, is_dir)) in
                        all.iter().enumerate().skip(offset).take(consumed)
                    {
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
        let _special =
            read_user_cstring(UserAddr::from_usize(args.args[0])).ok_or(Errno::EFAULT)?;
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
}

use sys_impl::*;
