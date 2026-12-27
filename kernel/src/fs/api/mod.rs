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

mod sys_impl;
use sys_impl::*;
