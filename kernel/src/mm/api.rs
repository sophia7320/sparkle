use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{Errno, SyscallArgs, SyscallResult};

    #[syscall(Brk, 214)]
    pub fn sys_brk(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::brk_current(ostd::mm::UserAddr::from_usize(args.args[0]))
    }

    #[syscall(Munmap, 215)]
    pub fn sys_munmap(args: &SyscallArgs) -> SyscallResult {
        {
            crate::task::process::munmap_current(
                ostd::mm::UserAddr::from_usize(args.args[0]),
                args.args[1],
            )
        }
    }

    #[syscall(Mmap, 222)]
    pub fn sys_mmap(args: &SyscallArgs) -> SyscallResult {
        {
            crate::task::process::mmap_current(
                ostd::mm::UserAddr::from_usize(args.args[0]),
                args.args[1],
                args.args[2],
                args.args[3],
                args.args[4] as isize,
                args.args[5],
            )
        }
    }

    #[syscall(Mlock, 228)]
    pub fn sys_mlock(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(Munlock, 229)]
    pub fn sys_munlock(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(Mlockall, 230)]
    pub fn sys_mlockall(args: &SyscallArgs) -> SyscallResult {
        if args.args[0] & !3 != 0 {
            return Err(Errno::EINVAL);
        }
        Ok(0)
    }

    #[syscall(Munlockall, 231)]
    pub fn sys_munlockall(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(Mlock2, 284)]
    pub fn sys_mlock2(args: &SyscallArgs) -> SyscallResult {
        if args.args[2] & !1 != 0 {
            return Err(Errno::EINVAL);
        }
        Ok(0)
    }

    #[syscall(Mprotect, 226)]
    pub fn sys_mprotect(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::mprotect_current(
            ostd::mm::UserAddr::from_usize(args.args[0]),
            args.args[1],
            args.args[2],
        )
    }

    #[syscall(Shmget, 194)]
    pub fn sys_shmget(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::shmget(args.args[0] as i32, args.args[1], args.args[2])
    }

    #[syscall(Shmctl, 195)]
    pub fn sys_shmctl(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::shmctl(args.args[0] as i32, args.args[1])
    }

    #[syscall(Shmat, 196)]
    pub fn sys_shmat(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::shmat(
            args.args[0] as i32,
            ostd::mm::UserAddr::from_usize(args.args[1]),
            args.args[2],
        )
    }

    #[syscall(Shmdt, 197)]
    pub fn sys_shmdt(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::shmdt(ostd::mm::UserAddr::from_usize(args.args[0]))
    }
}

pub use handlers::*;
