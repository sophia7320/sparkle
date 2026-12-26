use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{Errno, SyscallArgs, SyscallResult};

    #[syscall(Syslog, 116)]
    pub fn sys_syslog(args: &SyscallArgs) -> SyscallResult {
        let action = args.args[0];
        match action {
            3 | 4 => Ok(0),
            10 => Ok(4096),
            8 | 5 | 6 | 7 | 9 => Ok(0),
            _ => Err(Errno::EINVAL),
        }
    }
}

pub use handlers::*;
