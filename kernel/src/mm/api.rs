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
}

pub use handlers::*;
