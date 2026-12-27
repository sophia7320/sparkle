use crate::syscall::syscall_api;

#[syscall_api]
mod handlers {
    use crate::syscall::{Errno, SyscallArgs, SyscallResult};

    static RANDOM_COUNTER: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(0x243f_6a88_85a3_08d3);

    fn next_random_seed() -> u64 {
        let counter =
            RANDOM_COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, core::sync::atomic::Ordering::Relaxed);
        let mut state =
            counter ^ (ostd::hal::current_time_us() as u64).rotate_left(23) ^ 0x9e37_79b9_7f4a_7c15;
        state ^= state >> 30;
        state = state.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        state ^= state >> 27;
        state = state.wrapping_mul(0x94d0_49bb_1331_11eb);
        state ^ (state >> 31)
    }

    #[syscall(GetPid, 172)]
    pub fn sys_getpid(args: &SyscallArgs) -> SyscallResult {
        {
            let _ = args;
            crate::task::process::current_pid()
        }
    }

    #[syscall(GetTid, 178)]
    pub fn sys_gettid(_args: &SyscallArgs) -> SyscallResult {
        crate::task::process::current_tid()
    }

    #[syscall(GetPpid, 173)]
    pub fn sys_getppid(args: &SyscallArgs) -> SyscallResult {
        {
            let _ = args;
            crate::task::process::current_ppid()
        }
    }

    #[syscall(Exit, 93)]
    pub fn sys_exit(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::exit_current(args.args[0] as i32)
    }

    #[syscall(ExitGroup, 94)]
    pub fn sys_exit_group(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::exit_current(args.args[0] as i32)
    }

    #[syscall(SchedYield, 124)]
    pub fn sys_sched_yield(args: &SyscallArgs) -> SyscallResult {
        {
            let _ = args;
            crate::task::process::yield_current()
        }
    }

    #[syscall(Clone, 220)]
    pub fn sys_clone(args: &SyscallArgs) -> SyscallResult {
        let new_sp = if args.args[1] == 0 {
            None
        } else {
            Some(ostd::mm::UserAddr::from_usize(args.args[1]))
        };
        crate::task::process::clone_current(
            args.args[0],
            new_sp,
            ostd::mm::UserAddr::from_usize(args.args[2]),
            ostd::mm::UserAddr::from_usize(args.args[crate::hal::CLONE_CHILD_TID_ARG]),
            args.args[crate::hal::CLONE_TLS_ARG],
            None,
            &[],
            &[],
        )
    }

    #[syscall(Execve, 221)]
    pub fn sys_execve(args: &SyscallArgs) -> SyscallResult {
        {
            let Some(path) =
                crate::syscall::read_user_cstring(ostd::mm::UserAddr::from_usize(args.args[0]))
            else {
                return Err(Errno::EFAULT);
            };
            let argv = crate::syscall::read_user_string_array(ostd::mm::UserAddr::from_usize(
                args.args[1],
            ))
            .ok_or(Errno::EFAULT)?;
            let envp = crate::syscall::read_user_string_array(ostd::mm::UserAddr::from_usize(
                args.args[2],
            ))
            .ok_or(Errno::EFAULT)?;
            crate::task::process::clone_current(
                crate::task::process::CLONE_REPLACE,
                None,
                ostd::mm::UserAddr::default(),
                ostd::mm::UserAddr::default(),
                0,
                Some(&path),
                &argv,
                &envp,
            )
        }
    }

    #[syscall(Wait4, 260)]
    pub fn sys_wait4(args: &SyscallArgs) -> SyscallResult {
        {
            crate::task::process::wait4_current(
                args.args[0] as i32,
                ostd::mm::UserAddr::from_usize(args.args[1]),
                args.args[2] as i32,
            )
        }
    }

    #[syscall(Times, 153)]
    pub fn sys_times(args: &SyscallArgs) -> SyscallResult {
        {
            let addr = args.args[0];
            if addr != 0 {
                let buf = [0u8; 32];
                crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(addr), &buf)?;
            }
            Ok(ostd::hal::current_time_ms() as isize)
        }
    }

    #[syscall(Uname, 160)]
    pub fn sys_uname(args: &SyscallArgs) -> SyscallResult {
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
            for (chunk, field) in buf.chunks_mut(65).zip(fields) {
                chunk[..field.len()].copy_from_slice(field);
            }
            crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[0]), &buf)?;
            Ok(0)
        }
    }

    #[syscall(GetTimeOfDay, 169)]
    pub fn sys_gettimeofday(args: &SyscallArgs) -> SyscallResult {
        {
            let now = ostd::hal::current_time_us();
            let mut buf = [0u8; 16];
            buf[..8].copy_from_slice(&(now / 1_000_000).to_le_bytes());
            buf[8..].copy_from_slice(&(now % 1_000_000).to_le_bytes());
            crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[0]), &buf)?;
            Ok(0)
        }
    }

    #[syscall(GetUid, 174)]
    pub fn sys_getuid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(GetEuid, 175)]
    pub fn sys_geteuid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(GetGid, 176)]
    pub fn sys_getgid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(GetEgid, 177)]
    pub fn sys_getegid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetUid, 146)]
    pub fn sys_setuid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetGid, 144)]
    pub fn sys_setgid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetReUid, 145)]
    pub fn sys_setreuid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetReGid, 143)]
    pub fn sys_setregid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetResUid, 147)]
    pub fn sys_setresuid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetResGid, 149)]
    pub fn sys_setresgid(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SetTidAddress, 96)]
    pub fn sys_set_tid_address(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::set_tid_address(ostd::mm::UserAddr::from_usize(args.args[0]))
    }

    #[syscall(SetRobustList, 99)]
    pub fn sys_set_robust_list(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::set_robust_list(
            ostd::mm::UserAddr::from_usize(args.args[0]),
            args.args[1],
        )
    }

    #[syscall(GetRobustList, 100)]
    pub fn sys_get_robust_list(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::get_robust_list(
            args.args[0] as i32,
            ostd::mm::UserAddr::from_usize(args.args[1]),
            ostd::mm::UserAddr::from_usize(args.args[2]),
        )
    }

    #[syscall(RtSigaction, 134)]
    pub fn sys_rt_sigaction(args: &SyscallArgs) -> SyscallResult {
        let signo = args.args[0] as i32;
        if !(1..=64).contains(&signo) || args.args[3] != 8 {
            return Err(Errno::EINVAL);
        }
        let new_action = if args.args[1] != 0 {
            let mut buf = [0u8; 32];
            crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[1]), &mut buf)?;
            Some(crate::task::process::SigAction {
                handler: u64::from_le_bytes(buf[0..8].try_into().unwrap()) as usize,
                flags: u64::from_le_bytes(buf[8..16].try_into().unwrap()) as usize,
                restorer: u64::from_le_bytes(buf[16..24].try_into().unwrap()) as usize,
                mask: u64::from_le_bytes(buf[24..32].try_into().unwrap()),
            })
        } else {
            None
        };
        let old = crate::task::process::set_sigaction(signo, new_action)?;
        if args.args[2] != 0 {
            let mut buf = [0u8; 32];
            buf[0..8].copy_from_slice(&(old.handler as u64).to_le_bytes());
            buf[8..16].copy_from_slice(&(old.flags as u64).to_le_bytes());
            buf[16..24].copy_from_slice(&(old.restorer as u64).to_le_bytes());
            buf[24..32].copy_from_slice(&old.mask.to_le_bytes());
            crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[2]), &buf)?;
        }
        Ok(0)
    }

    #[syscall(RtSigsuspend, 133)]
    pub fn sys_rt_sigsuspend(args: &SyscallArgs) -> SyscallResult {
        if args.args[1] != 8 {
            return Err(Errno::EINVAL);
        }
        let mut buf = [0u8; 8];
        crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[0]), &mut buf)?;
        crate::task::process::sigsuspend_current(u64::from_le_bytes(buf))
    }

    #[syscall(RtSigprocmask, 135)]
    pub fn sys_rt_sigprocmask(args: &SyscallArgs) -> SyscallResult {
        let how = args.args[0];
        if how > 2 || args.args[3] != 8 {
            return Err(Errno::EINVAL);
        }
        let set = if args.args[1] != 0 {
            let mut buf = [0u8; 8];
            crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[1]), &mut buf)?;
            Some(u64::from_le_bytes(buf))
        } else {
            None
        };
        let old = crate::task::process::set_sigprocmask(how, set)?;
        if args.args[2] != 0 {
            crate::mm::copy_to_user(
                ostd::mm::UserAddr::from_usize(args.args[2]),
                &old.to_le_bytes(),
            )?;
        }
        Ok(0)
    }

    #[syscall(RtSigreturn, 139)]
    pub fn sys_rt_sigreturn(_args: &SyscallArgs) -> SyscallResult {
        crate::task::process::sigreturn_current()
    }

    #[syscall(RtSigtimedwait, 137)]
    pub fn sys_rt_sigtimedwait(args: &SyscallArgs) -> SyscallResult {
        if args.args[3] != 8 {
            return Err(Errno::EINVAL);
        }
        let mut buf = [0u8; 8];
        crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[0]), &mut buf)?;
        let set = u64::from_le_bytes(buf);
        let timeout_ms = if args.args[2] == 0 {
            None
        } else {
            let mut ts = [0u8; 16];
            crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[2]), &mut ts)?;
            let sec = i64::from_le_bytes(ts[..8].try_into().unwrap());
            let nsec = i64::from_le_bytes(ts[8..].try_into().unwrap());
            if sec < 0 || nsec < 0 || nsec >= 1_000_000_000 {
                return Err(Errno::EINVAL);
            }
            let ms = (sec as u64)
                .saturating_mul(1000)
                .saturating_add((nsec as u64).div_ceil(1_000_000));
            Some(ms)
        };
        crate::task::process::sigtimedwait_current(
            set,
            ostd::mm::UserAddr::from_usize(args.args[1]),
            timeout_ms,
        )
    }

    fn read_timeval(raw: &[u8]) -> Result<u64, Errno> {
        let sec = i64::from_le_bytes(raw[0..8].try_into().unwrap());
        let usec = i64::from_le_bytes(raw[8..16].try_into().unwrap());
        if sec < 0 || usec < 0 || usec >= 1_000_000 {
            return Err(Errno::EINVAL);
        }
        Ok((sec as u64)
            .saturating_mul(1_000_000)
            .saturating_add(usec as u64))
    }

    fn read_itimerval(addr: usize) -> Result<(u64, u64), Errno> {
        let mut buf = [0u8; 32];
        crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(addr), &mut buf)?;
        Ok((read_timeval(&buf[0..16])?, read_timeval(&buf[16..32])?))
    }

    fn write_itimerval(addr: usize, interval_us: u64, value_us: u64) -> Result<(), Errno> {
        let mut buf = [0u8; 32];
        for (slot, micros) in buf.chunks_mut(16).zip([interval_us, value_us]) {
            slot[0..8].copy_from_slice(&((micros / 1_000_000) as i64).to_le_bytes());
            slot[8..16].copy_from_slice(&((micros % 1_000_000) as i64).to_le_bytes());
        }
        crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(addr), &buf)
    }

    #[syscall(Getitimer, 102)]
    pub fn sys_getitimer(args: &SyscallArgs) -> SyscallResult {
        let (interval_us, remaining_us) =
            crate::task::process::get_real_timer(args.args[0] as i32)?;
        if args.args[1] == 0 {
            return Err(Errno::EFAULT);
        }
        write_itimerval(args.args[1], interval_us, remaining_us)?;
        Ok(0)
    }

    #[syscall(Setitimer, 103)]
    pub fn sys_setitimer(args: &SyscallArgs) -> SyscallResult {
        let which = args.args[0] as i32;
        let new = if args.args[1] != 0 {
            let (interval_us, value_us) = read_itimerval(args.args[1])?;
            Some((interval_us, value_us))
        } else {
            None
        };
        let (old_interval, old_remaining) = crate::task::process::set_real_timer(which, new)?;
        if args.args[2] != 0 {
            write_itimerval(args.args[2], old_interval, old_remaining)?;
        }
        Ok(0)
    }

    #[syscall(ClockGettime, 113)]
    pub fn sys_clock_gettime(args: &SyscallArgs) -> SyscallResult {
        let now = ostd::hal::current_time_us();
        let mut buf = [0u8; 16];
        buf[..8].copy_from_slice(&(now / 1_000_000).to_le_bytes());
        buf[8..].copy_from_slice(&((now % 1_000_000) * 1_000).to_le_bytes());
        crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[1]), &buf)?;
        Ok(0)
    }

    #[syscall(ClockGetres, 114)]
    pub fn sys_clock_getres(args: &SyscallArgs) -> SyscallResult {
        let mut buf = [0u8; 16];
        buf[8..].copy_from_slice(&1u64.to_le_bytes());
        crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[1]), &buf)?;
        Ok(0)
    }

    #[syscall(ClockNanosleep, 115)]
    pub fn sys_clock_nanosleep(args: &SyscallArgs) -> SyscallResult {
        let clockid = args.args[0];
        if clockid != 0 && clockid != 1 {
            return Err(Errno::EINVAL);
        }
        let flags = args.args[1];
        let mut buf = [0u8; 16];
        crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[2]), &mut buf)?;
        let sec = u64::from_le_bytes(
            buf[..8]
                .try_into()
                .expect("clock_nanosleep timespec seconds are 8 bytes"),
        );
        let nsec = u64::from_le_bytes(
            buf[8..]
                .try_into()
                .expect("clock_nanosleep timespec nanoseconds are 8 bytes"),
        );
        if nsec >= 1_000_000_000 {
            return Err(Errno::EINVAL);
        }
        let requested_ms = sec
            .saturating_mul(1000)
            .saturating_add(nsec.div_ceil(1_000_000));
        let ms = if flags & 1 != 0 {
            requested_ms.saturating_sub(ostd::hal::current_time_ms())
        } else {
            requested_ms
        };
        crate::task::process::sleep_current(ms);
        Ok(0)
    }

    #[syscall(Prlimit64, 261)]
    pub fn sys_prlimit64(args: &SyscallArgs) -> SyscallResult {
        let new = if args.args[2] != 0 {
            let mut buf = [0u8; 16];
            crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[2]), &mut buf)?;
            Some((
                u64::from_le_bytes(buf[..8].try_into().unwrap()),
                u64::from_le_bytes(buf[8..].try_into().unwrap()),
            ))
        } else {
            None
        };
        let old = crate::task::process::prlimit_current(args.args[0] as i32, args.args[1], new)?;
        if args.args[3] != 0 {
            let mut buf = [0u8; 16];
            buf[..8].copy_from_slice(&old.0.to_le_bytes());
            buf[8..].copy_from_slice(&old.1.to_le_bytes());
            crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(args.args[3]), &buf)?;
        }
        Ok(0)
    }

    #[syscall(GetRandom, 278)]
    pub fn sys_getrandom(args: &SyscallArgs) -> SyscallResult {
        let addr = ostd::mm::UserAddr::from_usize(args.args[0]);
        let len = args.args[1];
        let mut seed = next_random_seed();
        let mut offset = 0usize;
        let mut chunk = [0u8; 256];
        while offset < len {
            let want = core::cmp::min(len - offset, chunk.len());
            for byte in &mut chunk[..want] {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *byte = seed as u8;
            }
            let va = ostd::mm::MemoryAddr::checked_add(addr, offset).ok_or(Errno::EFAULT)?;
            crate::mm::copy_to_user(va, &chunk[..want])?;
            offset += want;
        }
        Ok(len as isize)
    }

    const SI_USER: i32 = 0;
    const SI_TKILL: i32 = -6;

    #[syscall(Kill, 129)]
    pub fn sys_kill(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::kill_pid(args.args[0] as i32, args.args[1] as i32, SI_USER)
    }

    #[syscall(Tkill, 130)]
    pub fn sys_tkill(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::kill_pid(args.args[0] as i32, args.args[1] as i32, SI_TKILL)
    }

    #[syscall(Tgkill, 131)]
    pub fn sys_tgkill(args: &SyscallArgs) -> SyscallResult {
        crate::task::process::kill_pid(args.args[1] as i32, args.args[2] as i32, SI_TKILL)
    }

    #[syscall(Sysinfo, 179)]
    pub fn sys_sysinfo(args: &SyscallArgs) -> SyscallResult {
        let addr = ostd::mm::UserAddr::from_usize(args.args[0]);
        let mut buf = [0u8; 112];
        let uptime = ostd::hal::current_time_ms() / 1000;
        buf[0..8].copy_from_slice(&(uptime as u64).to_le_bytes());
        let total = 256u64 * 1024 * 1024;
        let free = 128u64 * 1024 * 1024;
        buf[32..40].copy_from_slice(&total.to_le_bytes());
        buf[40..48].copy_from_slice(&free.to_le_bytes());
        let procs = crate::task::process::process_snapshot().len() as u16;
        buf[80..82].copy_from_slice(&procs.to_le_bytes());
        buf[104..108].copy_from_slice(&1u32.to_le_bytes());
        crate::mm::copy_to_user(addr, &buf)?;
        Ok(0)
    }

    #[syscall(SchedSetParam, 118)]
    pub fn sys_sched_setparam(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SchedSetScheduler, 119)]
    pub fn sys_sched_setscheduler(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SchedGetScheduler, 120)]
    pub fn sys_sched_getscheduler(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SchedGetParam, 121)]
    pub fn sys_sched_getparam(args: &SyscallArgs) -> SyscallResult {
        let addr = ostd::mm::UserAddr::from_usize(args.args[1]);
        crate::mm::copy_to_user(addr, &[0u8; 4])?;
        Ok(0)
    }

    #[syscall(SchedSetAffinity, 122)]
    pub fn sys_sched_setaffinity(_args: &SyscallArgs) -> SyscallResult {
        Ok(0)
    }

    #[syscall(SchedGetAffinity, 123)]
    pub fn sys_sched_getaffinity(args: &SyscallArgs) -> SyscallResult {
        let size = core::cmp::min(args.args[1], 128);
        if size == 0 {
            return Err(Errno::EINVAL);
        }
        let addr = ostd::mm::UserAddr::from_usize(args.args[2]);
        let mut mask = [0u8; 128];
        mask[0] = 1;
        crate::mm::copy_to_user(addr, &mask[..size])?;
        Ok(size as isize)
    }

    #[syscall(SchedGetPriorityMax, 125)]
    pub fn sys_sched_get_priority_max(_args: &SyscallArgs) -> SyscallResult {
        Ok(99)
    }

    #[syscall(SchedGetPriorityMin, 126)]
    pub fn sys_sched_get_priority_min(_args: &SyscallArgs) -> SyscallResult {
        Ok(1)
    }

    #[syscall(Nanosleep, 101)]
    pub fn sys_nanosleep(args: &SyscallArgs) -> SyscallResult {
        {
            let mut buf = [0u8; 16];
            crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(args.args[0]), &mut buf)?;
            let sec = u64::from_le_bytes(
                buf[..8]
                    .try_into()
                    .expect("nanosleep timespec seconds are 8 bytes"),
            );
            let nsec = u64::from_le_bytes(
                buf[8..]
                    .try_into()
                    .expect("nanosleep timespec nanoseconds are 8 bytes"),
            );
            if nsec >= 1_000_000_000 {
                return Err(Errno::EINVAL);
            }
            let ms = sec
                .saturating_mul(1000)
                .saturating_add(nsec.div_ceil(1_000_000));
            crate::task::process::sleep_current(ms);
            Ok(0)
        }
    }

    #[syscall(Setsid, 157)]
    pub fn sys_setsid(_args: &SyscallArgs) -> SyscallResult {
        crate::task::process::current_pid_value()
            .map(|pid| pid as isize)
            .ok_or(Errno::ESRCH)
    }

    #[syscall(Getrusage, 165)]
    pub fn sys_getrusage(args: &SyscallArgs) -> SyscallResult {
        let addr = args.args[1];
        if addr == 0 {
            return Err(Errno::EFAULT);
        }
        let zeros = [0u8; 144];
        crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(addr), &zeros)?;
        Ok(0)
    }
}

pub use handlers::*;
