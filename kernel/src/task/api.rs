use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{Errno, SyscallArgs, SyscallResult};

    #[syscall(GetPid, 172)]
    pub fn sys_getpid(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let _ = args;
            crate::task::process::current_pid()
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Ok(1)
        }
    }

    #[syscall(GetPpid, 173)]
    pub fn sys_getppid(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let _ = args;
            crate::task::process::current_ppid()
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Exit, 93)]
    pub fn sys_exit(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            crate::task::process::exit_current(args.args[0] as i32)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            crate::hal::exit(args.args[0] as i32)
        }
    }

    #[syscall(ExitGroup, 94)]
    pub fn sys_exit_group(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            crate::task::process::exit_current(args.args[0] as i32)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            crate::hal::exit(args.args[0] as i32)
        }
    }

    #[syscall(SchedYield, 124)]
    pub fn sys_sched_yield(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let _ = args;
            crate::task::process::yield_current()
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Ok(0)
        }
    }

    #[syscall(Clone, 220)]
    pub fn sys_clone(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let new_sp = if args.args[1] == 0 {
                None
            } else {
                Some(ostd::mm::UserAddr::from_usize(args.args[1]))
            };
            crate::task::process::fork_current(new_sp)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Execve, 221)]
    pub fn sys_execve(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let Some(path) =
                crate::syscall::read_user_cstring(ostd::mm::UserAddr::from_usize(args.args[0]))
            else {
                return Err(Errno::EFAULT);
            };
            crate::task::process::execve_current(&path)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Wait4, 260)]
    pub fn sys_wait4(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            crate::task::process::wait4_current(
                args.args[0] as i32,
                ostd::mm::UserAddr::from_usize(args.args[1]),
                args.args[2] as i32,
            )
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Times, 153)]
    pub fn sys_times(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let addr = args.args[0];
            if addr != 0 {
                let buf = [0u8; 32];
                crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(addr), &buf)?;
            }
            Ok(ostd::hal::current_time_ms() as isize)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Uname, 160)]
    pub fn sys_uname(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let mut buf = [0u8; 65 * 6];
            let fields: [&[u8]; 6] = [
                b"Linux",
                b"sparkle",
                b"6.0.0",
                b"sparkle",
                ostd::hal::ARCH_NAME.as_bytes(),
                b"(none)",
            ];
            for (index, field) in fields.iter().enumerate() {
                let start = index * 65;
                buf[start..start + field.len()].copy_from_slice(field);
            }
            crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[0]), &buf)?;
            Ok(0)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(GetTimeOfDay, 169)]
    pub fn sys_gettimeofday(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let now = ostd::hal::current_time_us();
            let mut buf = [0u8; 16];
            buf[..8].copy_from_slice(&(now / 1_000_000).to_le_bytes());
            buf[8..].copy_from_slice(&(now % 1_000_000).to_le_bytes());
            crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[0]), &buf)?;
            Ok(0)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }

    #[syscall(Nanosleep, 101)]
    pub fn sys_nanosleep(args: &SyscallArgs) -> SyscallResult {
        #[cfg(target_arch = "riscv64")]
        {
            let mut buf = [0u8; 16];
            crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[0]), &mut buf)?;
            let sec = u64::from_le_bytes(
                buf[..8]
                    .try_into()
                    .expect("nanosleep timespec seconds are 8 bytes"),
            );
            let usec = u64::from_le_bytes(
                buf[8..]
                    .try_into()
                    .expect("nanosleep timespec microseconds are 8 bytes"),
            );
            if usec >= 1_000_000 {
                return Err(Errno::EINVAL);
            }
            let ms = sec
                .saturating_mul(1000)
                .saturating_add(usec / 1000);
            ostd::hal::busy_wait_ms(ms);
            Ok(0)
        }
        #[cfg(not(target_arch = "riscv64"))]
        {
            let _ = args;
            Err(Errno::ENOSYS)
        }
    }
}

pub use handlers::*;
