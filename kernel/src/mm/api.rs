use crate::syscall::syscall_api;

#[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
const ENOSYS: isize = -38;

#[syscall_api]
mod handlers {
    #[allow(unused_imports)]
    use super::*;
    use crate::syscall::{SyscallArgs, SyscallResult};

    #[syscall(Brk, 214)]
    pub fn sys_brk(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::brk_current(args.args[0])
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Munmap, 215)]
    pub fn sys_munmap(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::munmap_current(args.args[0], args.args[1])
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Mmap, 222)]
    pub fn sys_mmap(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::mmap_current(
                args.args[0],
                args.args[1],
                args.args[2],
                args.args[3],
                args.args[4] as isize,
                args.args[5],
            )
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }
}

pub use handlers::*;
