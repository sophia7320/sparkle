use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    #[cfg(not(target_arch = "riscv64"))]
    use crate::syscall::Errno;
    use crate::syscall::{SyscallArgs, SyscallResult};

    #[syscall(Brk, 214)]
    pub fn sys_brk(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            crate::task::process::brk_current(ostd::mm::UserAddr::from_usize(args.args[0]))
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Munmap, 215)]
    pub fn sys_munmap(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            crate::task::process::munmap_current(
                ostd::mm::UserAddr::from_usize(args.args[0]),
                args.args[1],
            )
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Mmap, 222)]
    pub fn sys_mmap(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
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
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }
}

pub use handlers::*;
