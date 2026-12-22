use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{SyscallArgs, SyscallResult};

    #[syscall(GetPid, 172)]
    pub fn sys_getpid(_args: &SyscallArgs) -> SyscallResult {
        0
    }
}

pub use handlers::*;
