use crate::syscall::{Errno, SyscallArgs, SyscallResult, syscall_api};

#[syscall_api]
mod handlers {
    use super::*;
    use crate::task::process;
    use ostd::mm::UserAddr;

    const FUTEX_WAIT: usize = 0;
    const FUTEX_WAKE: usize = 1;
    const FUTEX_REQUEUE: usize = 3;
    const FUTEX_CMP_REQUEUE: usize = 4;
    const FUTEX_WAIT_BITSET: usize = 9;
    const FUTEX_WAKE_BITSET: usize = 10;
    const FUTEX_CMD_MASK: usize = 0x7f;

    fn read_timeout_ms(addr: usize) -> Result<Option<u64>, Errno> {
        if addr == 0 {
            return Ok(None);
        }
        let mut buf = [0u8; 16];
        crate::mm::copy_from_user(UserAddr::from_usize(addr), &mut buf)?;
        let sec = u64::from_le_bytes(buf[..8].try_into().unwrap());
        let nsec = u64::from_le_bytes(buf[8..].try_into().unwrap());
        if nsec >= 1_000_000_000 {
            return Err(Errno::EINVAL);
        }
        Ok(Some(
            sec.saturating_mul(1000)
                .saturating_add(nsec.div_ceil(1_000_000)),
        ))
    }

    #[syscall(Futex, 98)]
    pub fn sys_futex(args: &SyscallArgs) -> SyscallResult {
        let addr = UserAddr::from_usize(args.args[0]);
        let op = args.args[1];
        let cmd = op & FUTEX_CMD_MASK;
        match cmd {
            FUTEX_WAIT => {
                let expected = args.args[2] as u32;
                let timeout = read_timeout_ms(args.args[3])?;
                process::futex_wait(addr, expected, timeout)
            }
            FUTEX_WAKE => process::futex_wake(addr, args.args[2]),
            FUTEX_WAIT_BITSET => {
                let expected = args.args[2] as u32;
                let timeout = read_timeout_ms(args.args[3])?;
                let timeout = timeout.map(|ms| ms.saturating_sub(crate::hal::current_time_ms()));
                process::futex_wait(addr, expected, timeout)
            }
            FUTEX_WAKE_BITSET => process::futex_wake(addr, args.args[2]),
            FUTEX_REQUEUE | FUTEX_CMP_REQUEUE => {
                let wake = args.args[2];
                let requeue = args.args[3];
                let new_addr = UserAddr::from_usize(args.args[4]);
                process::futex_requeue(addr, new_addr, wake, requeue)
            }
            _ => Err(Errno::ENOSYS),
        }
    }
}

pub use handlers::*;
