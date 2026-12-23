use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{SyscallArgs, SyscallResult};

    const EBADF: SyscallResult = -9;
    const EFAULT: SyscallResult = -14;
    const EINVAL: SyscallResult = -22;

    #[syscall(Write, 64)]
    pub fn sys_write(args: &SyscallArgs) -> SyscallResult {
        let fd = args.args[0];
        let addr = args.args[1];
        let len = args.args[2];
        if fd != 1 && fd != 2 {
            return EBADF;
        }
        if len == 0 {
            return 0;
        }
        let Ok(result) = isize::try_from(len) else {
            return EINVAL;
        };
        let mut buf = [0u8; 256];
        let mut done = 0usize;
        while done < len {
            let chunk = core::cmp::min(len - done, buf.len());
            let Some(va) = addr.checked_add(done) else {
                return EFAULT;
            };
            if !ostd::mm::copy_from_user(va, &mut buf[..chunk]) {
                return EFAULT;
            }
            ostd::hal::console_write_bytes(&buf[..chunk]);
            done += chunk;
        }
        result
    }
}

pub use handlers::*;
