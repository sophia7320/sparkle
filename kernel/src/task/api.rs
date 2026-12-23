use crate::syscall::syscall_api;

#[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
const ENOSYS: isize = -38;

#[syscall_api]
mod handlers {
    #[allow(unused_imports)]
    use super::*;
    use crate::syscall::{SyscallArgs, SyscallResult};

    #[syscall(GetPid, 172)]
    pub fn sys_getpid(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let _ = args;
            crate::task::process::current_pid()
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            1
        }
    }

    #[syscall(GetPpid, 173)]
    pub fn sys_getppid(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let _ = args;
            crate::task::process::current_ppid()
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Exit, 93)]
    pub fn sys_exit(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::exit_current(args.args[0] as i32)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            crate::hal::exit(args.args[0] as i32)
        }
    }

    #[syscall(ExitGroup, 94)]
    pub fn sys_exit_group(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::exit_current(args.args[0] as i32)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            crate::hal::exit(args.args[0] as i32)
        }
    }

    #[syscall(SchedYield, 124)]
    pub fn sys_sched_yield(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let _ = args;
            crate::task::process::yield_current()
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            0
        }
    }

    #[syscall(Clone, 220)]
    pub fn sys_clone(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let new_sp = if args.args[1] == 0 {
                None
            } else {
                Some(args.args[1])
            };
            crate::task::process::fork_current(new_sp)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Execve, 221)]
    pub fn sys_execve(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let Some(path) = crate::syscall::read_user_cstring(args.args[0]) else {
                return -14;
            };
            crate::task::process::execve_current(&path)
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Wait4, 260)]
    pub fn sys_wait4(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            crate::task::process::wait4_current(
                args.args[0] as i32,
                args.args[1],
                args.args[2] as i32,
            )
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Times, 153)]
    pub fn sys_times(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let addr = args.args[0];
            if addr != 0 {
                let buf = [0u8; 32];
                if !ostd::mm::copy_to_user(addr, &buf) {
                    return -14;
                }
            }
            ostd::hal::current_time_ms() as SyscallResult
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Uname, 160)]
    pub fn sys_uname(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let mut buf = [0u8; 65 * 6];
            let fields: [&[u8]; 6] = [
                b"Linux",
                b"sparkle",
                b"6.0.0",
                b"sparkle",
                b"riscv64",
                b"(none)",
            ];
            for (index, field) in fields.iter().enumerate() {
                let start = index * 65;
                buf[start..start + field.len()].copy_from_slice(field);
            }
            if !ostd::mm::copy_to_user(args.args[0], &buf) {
                return -14;
            }
            0
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(GetTimeOfDay, 169)]
    pub fn sys_gettimeofday(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let now = ostd::hal::current_time_us();
            let mut buf = [0u8; 16];
            buf[..8].copy_from_slice(&(now / 1_000_000).to_le_bytes());
            buf[8..].copy_from_slice(&(now % 1_000_000).to_le_bytes());
            if !ostd::mm::copy_to_user(args.args[0], &buf) {
                return -14;
            }
            0
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }

    #[syscall(Nanosleep, 101)]
    pub fn sys_nanosleep(args: &SyscallArgs) -> SyscallResult {
        #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
        {
            let mut buf = [0u8; 16];
            if !ostd::mm::copy_from_user(args.args[0], &mut buf) {
                return -14;
            }
            let sec = u64::from_le_bytes(buf[..8].try_into().unwrap_or([0; 8]));
            let usec = u64::from_le_bytes(buf[8..].try_into().unwrap_or([0; 8]));
            ostd::hal::busy_wait_ms(sec.saturating_mul(1000) + usec / 1000);
            0
        }
        #[cfg(not(all(feature = "basic-test", target_arch = "riscv64")))]
        {
            let _ = args;
            ENOSYS
        }
    }
}

pub use handlers::*;
