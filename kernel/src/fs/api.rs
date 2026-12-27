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
    pub fn sys_readlinkat(_args: &SyscallArgs) -> SyscallResult {
        Err(Errno::EINVAL)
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
    use crate::fs::vfs::{normalize, with_vfs};
    use crate::syscall::{Errno, SyscallArgs, SyscallResult, read_user_cstring};
    use crate::task::process::{FdKind, with_current_process};
    use alloc::string::{String, ToString};
    use alloc::vec;
    use alloc::vec::Vec;
    use ostd::mm::{MemoryAddr, PAGE_SIZE, UserAddr};

    const AT_FDCWD: isize = -100;
    static TMPFILE_SEQ: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);

    bitflags::bitflags! {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        struct OpenFlags: usize {
            const WRONLY = 0x1;
            const ACCMODE = 0x3;
            const CREATE = 0x40;
            const TRUNC = 0x200;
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
            with_current_process(|proc| match proc.get_fd(fd) {
                Some(FdKind::Dir { path, .. }) => Some(path.clone()),
                _ => None,
            })
            .ok_or(Errno::EBADF)?
            .ok_or(Errno::ENOTDIR)?
        };
        Ok(normalize(&base, path))
    }

    fn get_fd_kind(fd: usize) -> Result<FdKind, Errno> {
        with_current_process(|proc| proc.get_fd(fd).cloned())
            .flatten()
            .ok_or(Errno::EBADF)
    }

    fn set_file_offset(fd: usize, offset: usize) {
        with_current_process(|proc| {
            if let Some(FdKind::File {
                offset: current, ..
            }) = proc.get_fd_mut(fd)
            {
                *current = offset;
            }
        });
    }

    fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno> {
        crate::mm::copy_to_user(addr, data)
    }

    fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno> {
        crate::mm::copy_from_user(addr, data)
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
            let kind = FdKind::File {
                path,
                offset: 0,
                readable: true,
                writable: true,
            };
            let fd = with_current_process(|proc| proc.alloc_fd(kind)).ok_or(Errno::EBADF)??;
            return Ok(fd as isize);
        }
        let canonical = resolve_at(args.args[0] as isize, &path)?;
        let access = flags & OpenFlags::ACCMODE;
        let readable = access != OpenFlags::WRONLY;
        let writable = !access.is_empty();
        let kind = with_vfs(|vfs| -> Result<FdKind, Errno> {
            if flags.contains(OpenFlags::DIRECTORY) {
                if vfs.is_dir(&canonical) {
                    return Ok(FdKind::Dir {
                        path: canonical.clone(),
                        offset: 0,
                    });
                }
                if vfs.exists(&canonical) {
                    return Err(Errno::ENOTDIR);
                }
                return Err(Errno::ENOENT);
            }
            if vfs.is_dir(&canonical) {
                return Ok(FdKind::Dir {
                    path: canonical.clone(),
                    offset: 0,
                });
            }
            if vfs.exists(&canonical) {
                if flags.contains(OpenFlags::TRUNC) && !vfs.truncate(&canonical, 0) {
                    return Err(Errno::ENOENT);
                }
                return Ok(FdKind::File {
                    path: canonical.clone(),
                    offset: 0,
                    readable,
                    writable,
                });
            }
            if flags.contains(OpenFlags::CREATE) {
                if vfs.create_file(&canonical) {
                    return Ok(FdKind::File {
                        path: canonical.clone(),
                        offset: 0,
                        readable,
                        writable,
                    });
                }
                return Err(Errno::ENOENT);
            }
            Err(Errno::ENOENT)
        })
        .ok_or(Errno::ENOENT)??;
        let fd = with_current_process(|proc| proc.alloc_fd(kind)).ok_or(Errno::EBADF)??;
        Ok(fd as isize)
    }

    pub fn close_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let kind = get_fd_kind(fd)?;
        let closed = with_current_process(|proc| proc.close_fd(fd)).ok_or(Errno::EBADF)?;
        if !closed {
            return Err(Errno::EBADF);
        }
        match kind {
            FdKind::PipeRead(id) => crate::task::process::wake_pipe_writers(id),
            FdKind::PipeWrite(id) => crate::task::process::wake_pipe_readers(id),
            FdKind::Socket { read_id, write_id } => {
                crate::task::process::wake_pipe_writers(read_id);
                crate::task::process::wake_pipe_readers(write_id);
            }
            _ => {}
        }
        Ok(0)
    }

    pub fn dup_impl(args: &SyscallArgs) -> SyscallResult {
        let old = args.args[0];
        let kind = get_fd_kind(old)?;
        let fd = with_current_process(|proc| proc.alloc_fd(kind)).ok_or(Errno::EBADF)??;
        Ok(fd as isize)
    }

    pub fn dup3_impl(args: &SyscallArgs) -> SyscallResult {
        let old = args.args[0];
        let new = args.args[1];
        let kind = get_fd_kind(old)?;
        with_current_process(|proc| proc.set_fd(new, kind)).ok_or(Errno::EBADF)??;
        Ok(new as isize)
    }

    pub fn pipe2_impl(args: &SyscallArgs) -> SyscallResult {
        let addr = UserAddr::from_usize(args.args[0]);
        let id = with_vfs(|vfs| vfs.create_pipe()).ok_or(Errno::ENOMEM)?;
        let (read_fd, write_fd) = with_current_process(|proc| -> Result<(usize, usize), Errno> {
            let read_fd = proc.alloc_fd(FdKind::PipeRead(id))?;
            let write_fd = match proc.alloc_fd(FdKind::PipeWrite(id)) {
                Ok(fd) => fd,
                Err(err) => {
                    proc.close_fd(read_fd);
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
        let (queue_a, queue_b) =
            with_vfs(|vfs| (vfs.create_pipe(), vfs.create_pipe())).ok_or(Errno::ENOMEM)?;
        let (fd_a, fd_b) = with_current_process(|proc| -> Result<(usize, usize), Errno> {
            let fd_a = proc.alloc_fd(FdKind::Socket {
                read_id: queue_a,
                write_id: queue_b,
            })?;
            let fd_b = match proc.alloc_fd(FdKind::Socket {
                read_id: queue_b,
                write_id: queue_a,
            }) {
                Ok(fd) => fd,
                Err(err) => {
                    proc.close_fd(fd_a);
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

    fn read_at_user(path: &str, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno> {
        let mut total = 0usize;
        let mut chunk = [0u8; 1024];
        while total < len {
            let want = core::cmp::min(len - total, chunk.len());
            let file_offset = offset.checked_add(total).ok_or(Errno::ERANGE)?;
            let count = with_vfs(|vfs| vfs.read_at(path, file_offset, &mut chunk[..want]))
                .flatten()
                .ok_or(Errno::ENOENT)?;
            if count == 0 {
                break;
            }
            let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
            copy_to_user(va, &chunk[..count])?;
            total += count;
            if count < want {
                break;
            }
        }
        Ok(total)
    }

    fn write_at_user(
        path: &str,
        offset: usize,
        addr: UserAddr,
        len: usize,
    ) -> Result<usize, Errno> {
        let mut total = 0usize;
        let mut chunk = [0u8; 512];
        while total < len {
            let want = core::cmp::min(len - total, chunk.len());
            let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
            copy_from_user(va, &mut chunk[..want])?;
            let file_offset = offset.checked_add(total).ok_or(Errno::ERANGE)?;
            let count = with_vfs(|vfs| vfs.write_at(path, file_offset, &chunk[..want]))
                .flatten()
                .ok_or(Errno::ENOENT)?;
            total += count;
        }
        Ok(total)
    }

    pub fn read_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = UserAddr::from_usize(args.args[1]);
        let len = args.args[2];
        let kind = get_fd_kind(fd)?;
        match kind {
            FdKind::Stdin => Ok(0),
            FdKind::Stdout | FdKind::Stderr | FdKind::Dir { .. } | FdKind::PipeWrite(_) => {
                Err(Errno::EBADF)
            }
            FdKind::PipeRead(id) | FdKind::Socket { read_id: id, .. } => {
                let mut buf = vec![0u8; core::cmp::min(len, 4096)];
                let count = with_vfs(|vfs| vfs.pipe_read(id, &mut buf))
                    .flatten()
                    .ok_or(Errno::EBADF)?;
                if count == 0 {
                    let _ = crate::task::process::wait_pipe_read(id, addr, len);
                    return Ok(0);
                }
                copy_to_user(addr, &buf[..count])?;
                crate::task::process::wake_pipe_writers(id);
                Ok(count as isize)
            }
            FdKind::File {
                path,
                offset,
                readable,
                ..
            } => {
                if !readable {
                    return Err(Errno::EBADF);
                }
                let total = read_at_user(&path, offset, addr, len)?;
                let next = offset.checked_add(total).ok_or(Errno::ERANGE)?;
                set_file_offset(fd, next);
                Ok(total as isize)
            }
        }
    }

    pub fn write_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = UserAddr::from_usize(args.args[1]);
        let len = args.args[2];
        let kind = get_fd_kind(fd)?;
        match kind {
            FdKind::Stdout | FdKind::Stderr => {
                let mut total = 0usize;
                let mut chunk = [0u8; 256];
                while total < len {
                    let want = core::cmp::min(len - total, chunk.len());
                    let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
                    copy_from_user(va, &mut chunk[..want])?;
                    ostd::hal::console_write_bytes(&chunk[..want]);
                    total += want;
                }
                Ok(total as isize)
            }
            FdKind::File {
                path,
                offset,
                writable,
                ..
            } => {
                if !writable {
                    return Err(Errno::EBADF);
                }
                let total = write_at_user(&path, offset, addr, len)?;
                let next = offset.checked_add(total).ok_or(Errno::ERANGE)?;
                set_file_offset(fd, next);
                Ok(total as isize)
            }
            FdKind::PipeWrite(id) | FdKind::Socket { write_id: id, .. } => {
                let mut total = 0usize;
                let mut chunk = [0u8; 256];
                while total < len {
                    let want = core::cmp::min(len - total, chunk.len());
                    let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
                    copy_from_user(va, &mut chunk[..want])?;
                    let count = with_vfs(|vfs| vfs.pipe_write(id, &chunk[..want]))
                        .flatten()
                        .ok_or(Errno::EBADF)?;
                    if count == 0 {
                        if total == 0 {
                            if crate::task::process::wait_pipe_write(id) {
                                return Ok(0);
                            }
                            return Err(Errno::EPIPE);
                        }
                        break;
                    }
                    total += count;
                }
                if total > 0 {
                    crate::task::process::wake_pipe_readers(id);
                }
                Ok(total as isize)
            }
            FdKind::Stdin | FdKind::Dir { .. } | FdKind::PipeRead(_) => Err(Errno::EBADF),
        }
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

    fn write_stat(
        addr: UserAddr,
        mode: u32,
        nlink: u32,
        size: u64,
        inode: u64,
        rdev: u64,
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
        copy_to_user(addr, &buf)?;
        Ok(0)
    }

    pub fn fstat_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = UserAddr::from_usize(args.args[1]);
        let kind = get_fd_kind(fd)?;
        let (mode, nlink, size, inode, rdev) = match kind {
            FdKind::Stdin | FdKind::Stdout | FdKind::Stderr => {
                (0o020666u32, 1u32, 0u64, 0u64, 0u64)
            }
            FdKind::PipeRead(_) | FdKind::PipeWrite(_) => (0o010600u32, 1u32, 0u64, 0u64, 0),
            FdKind::Socket { .. } => (0o140777u32, 1u32, 0u64, 0u64, 0),
            FdKind::Dir { path, .. } | FdKind::File { path, .. } => {
                let meta = with_vfs(|vfs| vfs.metadata(&path))
                    .flatten()
                    .ok_or(Errno::ENOENT)?;
                (
                    meta.mode,
                    meta.nlink,
                    meta.size,
                    meta.inode,
                    rdev_for_path(&path),
                )
            }
        };
        write_stat(addr, mode, nlink, size, inode, rdev)
    }

    pub fn fcntl_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let cmd = args.args[1];
        let arg = args.args[2];
        let kind = get_fd_kind(fd)?;
        match cmd {
            0 | 1030 => {
                let new_fd = with_current_process(|proc| proc.alloc_fd_from(arg, kind))
                    .ok_or(Errno::EBADF)??;
                Ok(new_fd as isize)
            }
            1 | 2 | 4 => Ok(0),
            3 => {
                let flags = match kind {
                    FdKind::File {
                        readable, writable, ..
                    } => match (readable, writable) {
                        (true, true) => 2,
                        (false, true) => 1,
                        _ => 0,
                    },
                    _ => 0,
                };
                Ok(flags)
            }
            _ => Ok(0),
        }
    }

    pub fn pread64_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = UserAddr::from_usize(args.args[1]);
        let len = args.args[2];
        let offset = args.args[3];
        let kind = get_fd_kind(fd)?;
        let FdKind::File { path, readable, .. } = kind else {
            return Err(Errno::EBADF);
        };
        if !readable {
            return Err(Errno::EBADF);
        }
        Ok(read_at_user(&path, offset, addr, len)? as isize)
    }

    pub fn pwrite64_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = UserAddr::from_usize(args.args[1]);
        let len = args.args[2];
        let offset = args.args[3];
        let kind = get_fd_kind(fd)?;
        let FdKind::File { path, writable, .. } = kind else {
            return Err(Errno::EBADF);
        };
        if !writable {
            return Err(Errno::EBADF);
        }
        Ok(write_at_user(&path, offset, addr, len)? as isize)
    }

    pub fn fsync_impl(args: &SyscallArgs) -> SyscallResult {
        let _ = get_fd_kind(args.args[0])?;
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
        let fd = args.args[0];
        let len = args.args[1];
        let kind = get_fd_kind(fd)?;
        let FdKind::File { path, writable, .. } = kind else {
            return Err(Errno::EINVAL);
        };
        if !writable {
            return Err(Errno::EBADF);
        }
        let truncated = with_vfs(|vfs| vfs.truncate(&path, len)).ok_or(Errno::ENOENT)?;
        if truncated {
            Ok(0)
        } else if !with_vfs(|vfs| vfs.exists(&path)).unwrap_or(false) {
            // shortcut: unlinked path-backed fd cannot resize data, accept for compatibility until inode refs
            Ok(0)
        } else {
            Err(Errno::EINVAL)
        }
    }

    pub fn lseek_impl(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let offset = args.args[1] as isize;
        let whence = args.args[2];
        let kind = get_fd_kind(fd)?;
        match kind {
            FdKind::File {
                path,
                offset: current,
                ..
            } => {
                let size = with_vfs(|vfs| vfs.metadata(&path))
                    .flatten()
                    .map(|meta| meta.size as isize)
                    .unwrap_or(0);
                let next = match whence {
                    0 => offset,
                    1 => current as isize + offset,
                    2 => size + offset,
                    _ => return Err(Errno::EINVAL),
                };
                if next < 0 {
                    return Err(Errno::EINVAL);
                }
                set_file_offset(fd, next as usize);
                Ok(next)
            }
            FdKind::Dir { offset, .. } => Ok(offset as isize),
            _ => Err(Errno::EINVAL),
        }
    }

    pub fn newfstatat_impl(args: &SyscallArgs) -> SyscallResult {
        let dirfd = args.args[0] as isize;
        let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
        let addr = UserAddr::from_usize(args.args[2]);
        if path.is_empty() {
            if args.args[3] & 0x1000 == 0 {
                return Err(Errno::EINVAL);
            }
            let kind = get_fd_kind(dirfd as usize)?;
            return match kind {
                FdKind::Dir { path, .. } | FdKind::File { path, .. } => {
                    let meta = with_vfs(|vfs| vfs.metadata(&path))
                        .flatten()
                        .ok_or(Errno::ENOENT)?;
                    write_stat(
                        addr,
                        meta.mode,
                        meta.nlink,
                        meta.size,
                        meta.inode,
                        rdev_for_path(&path),
                    )
                }
                FdKind::Stdin | FdKind::Stdout | FdKind::Stderr => {
                    write_stat(addr, 0o020666, 1, 0, 0, 0)
                }
                FdKind::PipeRead(_) | FdKind::PipeWrite(_) => {
                    write_stat(addr, 0o010600, 1, 0, 0, 0)
                }
                FdKind::Socket { .. } => write_stat(addr, 0o140777, 1, 0, 0, 0),
            };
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
        )
    }

    fn fd_metadata(fd: usize) -> Result<(u32, u32, u64, u64), Errno> {
        let kind = get_fd_kind(fd)?;
        match kind {
            FdKind::Stdin | FdKind::Stdout | FdKind::Stderr => Ok((0o020666u32, 1u32, 0u64, 0u64)),
            FdKind::PipeRead(_) | FdKind::PipeWrite(_) => Ok((0o010600u32, 1u32, 0u64, 0u64)),
            FdKind::Socket { .. } => Ok((0o140777u32, 1u32, 0u64, 0u64)),
            FdKind::Dir { path, .. } | FdKind::File { path, .. } => {
                let meta = with_vfs(|vfs| vfs.metadata(&path))
                    .flatten()
                    .ok_or(Errno::ENOENT)?;
                Ok((meta.mode, meta.nlink, meta.size, meta.inode))
            }
        }
    }

    pub fn statx_impl(args: &SyscallArgs) -> SyscallResult {
        const AT_EMPTY_PATH: usize = 0x1000;
        let fd = args.args[0];
        let path_addr = UserAddr::from_usize(args.args[1]);
        let flags = args.args[2];
        let buf_addr = UserAddr::from_usize(args.args[4]);
        let path = read_user_cstring(path_addr).ok_or(Errno::EFAULT)?;
        let (mode, nlink, size, inode) = if flags & AT_EMPTY_PATH != 0 && path.is_empty() {
            fd_metadata(fd)?
        } else {
            let canonical = resolve_at(fd as isize, &path)?;
            let meta = with_vfs(|vfs| vfs.metadata(&canonical))
                .flatten()
                .ok_or(Errno::ENOENT)?;
            (meta.mode, meta.nlink, meta.size, meta.inode)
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
        copy_to_user(buf_addr, &buf)?;
        Ok(0)
    }

    fn ppoll_revents(kind: &FdKind, events: u16) -> u16 {
        const POLLIN: u16 = 0x1;
        const POLLOUT: u16 = 0x4;
        const POLLERR: u16 = 0x8;
        const POLLHUP: u16 = 0x10;
        const POLLNVAL: u16 = 0x20;
        match kind {
            FdKind::PipeRead(id) => {
                let Some(poll) = with_vfs(|vfs| vfs.pipe_poll(*id)).flatten() else {
                    return POLLNVAL;
                };
                let mut rev = 0;
                if events & POLLIN != 0 && poll.readable {
                    rev |= POLLIN;
                }
                if !crate::task::process::has_pipe_writer(*id) {
                    rev |= POLLHUP;
                }
                rev
            }
            FdKind::PipeWrite(id) => {
                let Some(poll) = with_vfs(|vfs| vfs.pipe_poll(*id)).flatten() else {
                    return POLLNVAL;
                };
                if !crate::task::process::has_pipe_reader(*id) {
                    return POLLERR;
                }
                if events & POLLOUT != 0 && poll.writable {
                    POLLOUT
                } else {
                    0
                }
            }
            FdKind::Socket { read_id, write_id } if !crate::net::is_token(*write_id) => {
                let Some(read_poll) = with_vfs(|vfs| vfs.pipe_poll(*read_id)).flatten() else {
                    return POLLNVAL;
                };
                let mut rev = 0;
                if events & POLLIN != 0 && read_poll.readable {
                    rev |= POLLIN;
                }
                if !crate::task::process::has_pipe_writer(*read_id) {
                    rev |= POLLHUP;
                }
                if !crate::task::process::has_pipe_reader(*write_id) {
                    rev |= POLLERR;
                } else if events & POLLOUT != 0
                    && with_vfs(|vfs| vfs.pipe_poll(*write_id))
                        .flatten()
                        .is_some_and(|poll| poll.writable)
                {
                    rev |= POLLOUT;
                }
                rev
            }
            _ => events & (POLLIN | POLLOUT),
        }
    }

    pub fn ppoll_impl(args: &SyscallArgs) -> SyscallResult {
        let fds_addr = UserAddr::from_usize(args.args[0]);
        let nfds = args.args[1];
        if nfds > 4096 {
            return Err(Errno::EINVAL);
        }
        let timeout_ms = if args.args[2] != 0 {
            let mut raw = [0u8; 16];
            copy_from_user(UserAddr::from_usize(args.args[2]), &mut raw)?;
            let sec = i64::from_le_bytes(raw[..8].try_into().unwrap());
            let nsec = i64::from_le_bytes(raw[8..].try_into().unwrap());
            if sec < 0 || nsec < 0 || nsec >= 1_000_000_000 {
                return Err(Errno::EINVAL);
            }
            Some(
                (sec as u64)
                    .saturating_mul(1000)
                    .saturating_add((nsec as u64).div_ceil(1_000_000)),
            )
        } else {
            None
        };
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
        let mut entries = Vec::with_capacity(nfds);
        let mut ready = 0isize;
        for index in 0..nfds {
            let mut raw = [0u8; 8];
            let slot = fds_addr
                .checked_add(index.checked_mul(8).ok_or(Errno::EINVAL)?)
                .ok_or(Errno::EFAULT)?;
            copy_from_user(slot, &mut raw)?;
            let fd = i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let events = u16::from_le_bytes([raw[4], raw[5]]);
            let revents = if fd < 0 {
                0u16
            } else {
                match get_fd_kind(fd as usize) {
                    Ok(kind) => ppoll_revents(&kind, events),
                    Err(_) => 0x20,
                }
            };
            raw[6..8].copy_from_slice(&revents.to_le_bytes());
            if revents != 0 {
                ready += 1;
            }
            entries.push((slot, raw));
        }
        let expired = deadline_ms != 0 && now_ms >= deadline_ms;
        if ready > 0 || expired {
            if active {
                crate::task::process::clear_poll_wait();
            }
            for (slot, raw) in entries {
                copy_to_user(slot, &raw)?;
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
        let removed = with_vfs(|vfs| {
            if flags & 0x200 != 0 {
                vfs.remove_dir(&canonical)
            } else {
                vfs.unlink(&canonical)
            }
        })
        .ok_or(Errno::ENOENT)?;
        if removed { Ok(0) } else { Err(Errno::ENOENT) }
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
        if renamed { Ok(0) } else { Err(Errno::ENOENT) }
    }

    pub fn renameat2_impl(args: &SyscallArgs) -> SyscallResult {
        if args.args[4] != 0 {
            return Err(Errno::EINVAL);
        }
        renameat_impl(args)
    }

    pub fn utimensat_impl(args: &SyscallArgs) -> SyscallResult {
        let path = read_user_cstring(UserAddr::from_usize(args.args[1])).ok_or(Errno::EFAULT)?;
        if path.is_empty() && args.args[3] & 0x1000 != 0 {
            let _ = get_fd_kind(args.args[0] as usize)?;
            return Ok(0);
        }
        let canonical = resolve_at(args.args[0] as isize, &path)?;
        let exists = with_vfs(|vfs| vfs.exists(&canonical)).ok_or(Errno::ENOENT)?;
        if exists { Ok(0) } else { Err(Errno::ENOENT) }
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
        let kind = get_fd_kind(fd)?;
        let FdKind::File { path, .. } = kind else {
            return Err(Errno::ENOTTY);
        };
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
        let _ = get_fd_kind(fd)?;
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
        let kind = get_fd_kind(fd)?;
        let FdKind::Dir { path, offset } = kind else {
            return Err(Errno::EBADF);
        };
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
        with_current_process(|proc| -> Result<isize, Errno> {
            let used = {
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
                    .ok_or(Errno::EFAULT)??
            };
            if let Some(FdKind::Dir { offset, .. }) = proc.get_fd_mut(fd) {
                *offset += consumed;
            }
            Ok(used as isize)
        })
        .ok_or(Errno::EFAULT)?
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
