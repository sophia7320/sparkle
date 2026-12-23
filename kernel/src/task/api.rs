use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::hal;
    use crate::syscall::{SyscallArgs, SyscallResult};

    #[syscall(GetPid, 172)]
    pub fn sys_getpid(_args: &SyscallArgs) -> SyscallResult {
        1
    }

    #[syscall(Exit, 93)]
    pub fn sys_exit(args: &SyscallArgs) -> SyscallResult {
        hal::exit(args.args[0] as i32)
    }
}

pub use handlers::*;
