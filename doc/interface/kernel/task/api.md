# `kernel::task::api`

源文件：`task/api.rs`。通过 `#[syscall_api] mod handlers` 生成 `pub enum Syscall`（52 个变体）与 `pub fn dispatch(num: u16, args: &crate::syscall::SyscallArgs) -> Option<crate::syscall::SyscallResult>`，并 `pub use handlers::*;` 导出全部处理函数（签名均为 `pub fn sys_*(args: &SyscallArgs) -> SyscallResult`）。当前源码共注册 52 个处理函数（含 `Getitimer`/`Setitimer`、`RtSigsuspend` 133、`RtSigtimedwait` 137、`Prlimit64` 261、`GetRandom` 278、`Setsid`、`Getrusage`；`RtSigaction`/`RtSigprocmask`/`RtSigsuspend`/`RtSigreturn`/`RtSigtimedwait`、`SetRobustList`/`GetRobustList` 与 `Prlimit64` 为真实实现）。

## 处理函数清单

| 编号 | 变体 / 处理函数 | 编号 | 变体 / 处理函数 |
| --- | --- | --- | --- |
| 93 | `Exit` / `sys_exit` | 94 | `ExitGroup` / `sys_exit_group` |
| 96 | `SetTidAddress` / `sys_set_tid_address` | 99 | `SetRobustList` / `sys_set_robust_list` |
| 100 | `GetRobustList` / `sys_get_robust_list` | — | — |
| 101 | `Nanosleep` / `sys_nanosleep` | 102 | `Getitimer` / `sys_getitimer` |
| 103 | `Setitimer` / `sys_setitimer` | 113 | `ClockGettime` / `sys_clock_gettime` |
| 114 | `ClockGetres` / `sys_clock_getres` | 115 | `ClockNanosleep` / `sys_clock_nanosleep` |
| 118 | `SchedSetParam` / `sys_sched_setparam` | 119 | `SchedSetScheduler` / `sys_sched_setscheduler` |
| 120 | `SchedGetScheduler` / `sys_sched_getscheduler` | 121 | `SchedGetParam` / `sys_sched_getparam` |
| 122 | `SchedSetAffinity` / `sys_sched_setaffinity` | 123 | `SchedGetAffinity` / `sys_sched_getaffinity` |
| 124 | `SchedYield` / `sys_sched_yield` | 125 | `SchedGetPriorityMax` / `sys_sched_get_priority_max` |
| 126 | `SchedGetPriorityMin` / `sys_sched_get_priority_min` | 129 | `Kill` / `sys_kill` |
| 130 | `Tkill` / `sys_tkill` | 131 | `Tgkill` / `sys_tgkill` |
| 133 | `RtSigsuspend` / `sys_rt_sigsuspend` | 134 | `RtSigaction` / `sys_rt_sigaction` |
| 135 | `RtSigprocmask` / `sys_rt_sigprocmask` | 137 | `RtSigtimedwait` / `sys_rt_sigtimedwait` |
| 139 | `RtSigreturn` / `sys_rt_sigreturn` | | |
| 143 | `SetReGid` / `sys_setregid` | | |
| 144 | `SetGid` / `sys_setgid` | 145 | `SetReUid` / `sys_setreuid` |
| 146 | `SetUid` / `sys_setuid` | 147 | `SetResUid` / `sys_setresuid` |
| 149 | `SetResGid` / `sys_setresgid` | 153 | `Times` / `sys_times` |
| 160 | `Uname` / `sys_uname` | 169 | `GetTimeOfDay` / `sys_gettimeofday` |
| 172 | `GetPid` / `sys_getpid` | 173 | `GetPpid` / `sys_getppid` |
| 174 | `GetUid` / `sys_getuid` | 175 | `GetEuid` / `sys_geteuid` |
| 176 | `GetGid` / `sys_getgid` | 177 | `GetEgid` / `sys_getegid` |
| 178 | `GetTid` / `sys_gettid` | 179 | `Sysinfo` / `sys_sysinfo` |
| 220 | `Clone` / `sys_clone` | 221 | `Execve` / `sys_execve` |
| 157 | `Setsid` / `sys_setsid` | 165 | `Getrusage` / `sys_getrusage` |
| 260 | `Wait4` / `sys_wait4` | 261 | `Prlimit64` / `sys_prlimit64` |
| 278 | `GetRandom` / `sys_getrandom` | | |

## 进程生命周期与标识

- **`sys_getpid`**：返回 `process::current_pid()`（当前线程组 `tgid`；无当前进程 `EINVAL`）。
- **`sys_gettid`**：返回 `process::current_tid()`（当前任务 `pid`；无当前进程 `EINVAL`）。
- **`sys_getppid`**：返回 `process::current_ppid()`（无当前进程 `EINVAL`）。
- **`sys_exit` / `sys_exit_group`**：均调用 `process::exit_current(args.args[0] as i32)`。当前 `exit_group` 不遍历/终止同 `tgid` 的其他线程，语义与单任务 `exit` 相同（见 `task/process.md`）；退出时会按信号规则通知父进程 `SIGCHLD`（仅当父进程设置了非默认/非忽略处理器）。
- **`sys_clone`**（`args[0]=flags,args[1]=new_sp,args[2]=parent_tid,args[3]=child_tid 或 tls,args[4]=tls 或 child_tid` 由 HAL 常量决定）：
  - `new_sp = if args[1] == 0 { None } else { Some(UserAddr::from_usize(args[1])) }`；
  - `child_tid = UserAddr::from_usize(args.args[crate::hal::CLONE_CHILD_TID_ARG])`（riscv64 下标 4，loongarch64 下标 3）；
  - `tls = args.args[crate::hal::CLONE_TLS_ARG]`（riscv64 下标 3，loongarch64 下标 4）；
  - 调用 `process::clone_current(args[0], new_sp, UserAddr(args[2]), child_tid, tls, None, &[])`。不传递路径/argv，因此仅 `CLONE_REPLACE` 位被置时该调用会因 `path=None` 返回 `EINVAL`（普通用户 `clone` 不置内部位）。
- **`sys_execve`**（`args[0]=path,args[1]=argv,args[2]=envp`）：读取用户路径（`read_user_cstring`，失败 `EFAULT`）；读取用户 argv 与 envp（`read_user_string_array`，各失败 `EFAULT`）；调用 `process::clone_current(CLONE_REPLACE, None, default, default, 0, Some(&path), &argv, &envp)`，成功替换当前镜像并返回 `0`，失败返回 `ENOENT`/`EINVAL`/`ENOEXEC`/`ENOMEM` 等；成功清空信号处置表、pending、altstack、robust list、sigwait 状态与 poll 等待状态，保留 `sig_mask`，并按 `FD_CLOEXEC` 关闭槽位（见 `task/process.md`）。
- **`sys_wait4`**（`args[0]=pid as i32,args[1]=status_addr,args[2]=options as i32,args[3]=rusage 忽略`）：调用 `process::wait4_current(pid, UserAddr(args[1]), options as i32)`；阻塞等待时信号可打断为 `EINTR`。
- **`sys_set_tid_address`**（`args[0]=addr`）：调用 `process::set_tid_address(UserAddr(args[0]))`：保存当前进程 `clear_child_tid` 并返回当前 `pid`；无当前进程 `EINVAL`。
- **`sys_set_robust_list`**（`args[0]=head,args[1]=len`）：调用 `process::set_robust_list(UserAddr(head), len)`；`len != 24`（`robust_list_head` 大小）返回 `EINVAL`；记录当前进程 `robust_list = head`，返回 `0`（无当前进程 `EINVAL`）。
- **`sys_get_robust_list`**（`args[0]=pid as i32,args[1]=head_ptr,args[2]=len_ptr`）：调用 `process::get_robust_list(pid, UserAddr(head_ptr), UserAddr(len_ptr))`；仅 `pid==0` 或当前 pid 合法（否则 `ESRCH`）；向用户写当前 `robust_list` 地址与 `len=24`，空指针或写失败 `EFAULT`。
- **`sys_kill`**（`args[0]=pid as i32,args[1]=sig as i32`）：`process::kill_pid(pid, sig, SI_USER=0)`（信号范围 0..=64；`sig==0` 仅做目标存在性探测；非零信号按信号处置/屏蔽投递，默认或 `SIGKILL` 强制终止目标所在线程组，并向 pending 信号记录 `si_code = 0` 与发送方 `tgid` 作为 `si_pid`）。
- **`sys_tkill`**（`args[0]=pid,args[1]=sig`）：`process::kill_pid(args[0] as i32, args[1] as i32, SI_TKILL=-6)`。
- **`sys_tgkill`**（`args[0]=tgid 忽略,args[1]=pid,args[2]=sig`）：`process::kill_pid(args[1] as i32, args[2] as i32, SI_TKILL=-6)`。
- **`sys_sched_yield`**：`process::yield_current()`（置 `resched=true`，返回 0）。
- **`sys_times`**（`args[0]=buf`）：若 `buf != 0` 向该地址写 32 字节全零；返回 `ostd::hal::current_time_ms() as isize`（毫秒，非 POSIX clock ticks；不填充真实 CPU 时间）；`buf` 复制失败返回 `EFAULT`。
- **`sys_prlimit64`**（`args[0]=pid,args[1]=resource,args[2]=new_limit,args[3]=old_limit`）：`new_limit != 0` 时读取 16 字节 `(cur: u64 LE, max: u64 LE)`（失败 `EFAULT`），否则 `None`；调用 `process::prlimit_current(pid as i32, resource, new)`：`resource >= 16` 返回 `EINVAL`，`pid != 0 && pid != 当前 pid` 返回 `ESRCH`；写入新限制时要求 `cur <= max` 否则 `EINVAL`；返回旧 `(cur, max)` 或错误。`old_limit != 0` 时向该地址写回旧 16 字节（失败 `EFAULT`）；返回 `Ok(0)`。默认表为 `RLIMIT_STACK(3)=(8 MiB, RLIM_INFINITY)`、`RLIMIT_NOFILE(7)=(1024, 1024)`，其余资源 `(u64::MAX, u64::MAX)`；`RLIMIT_NOFILE` 的软上限约束进程 fd 分配（与 `MAX_FDS = 1024` 取较小值）。
- **`sys_setsid`**（`args` 忽略）：返回 `process::current_pid_value().map(|pid| pid as isize).ok_or(Errno::ESRCH)`；不创建会话/进程组状态。
- **`sys_getrusage`**（`args[0]=who` 忽略，`args[1]=usage_ptr`）：`usage_ptr == 0 → EFAULT`；向该用户地址写 144 字节全零 `rusage`（失败 `EFAULT`）；返回 `Ok(0)`。

## 信号处理

- **`sys_rt_sigsuspend`**（`args[0]=mask_ptr,args[1]=sigsetsize`）：要求 `sigsetsize == 8` 否则 `EINVAL`；读取用户 8 字节 `mask`（失败 `EFAULT`）；调用 `process::sigsuspend_current(mask)`。
- **`sys_rt_sigaction`**（`args[0]=signo,args[1]=act,args[2]=oldact,args[3]=sigsetsize`）：
  - 要求 `signo` 在 `1..=64` 且 `sigsetsize == 8`，否则 `EINVAL`；
  - 若 `act != 0`：从用户地址读取 32 字节 `sigaction` 布局（偏移 0 `handler: u64`、8 `flags: u64`、16 `restorer: u64`、24 `mask: u64`，均小端；读取失败 `EFAULT`），构造 `SigAction`；否则 `None`（仅查询）；
  - 调用 `process::set_sigaction(signo, new_action)?`：无当前进程/任务 `EINVAL`；对 `SIGKILL`/`SIGSTOP` 仅允许设置 `handler==SIG_DFL && flags==0 && mask==0`（否则 `EINVAL`）；保存动作到当前线程组（`tgid` 相同）的所有进程；`handler==SIG_IGN` 时清除该信号的 pending 位；返回当前进程旧 `SigAction`；
  - 若 `oldact != 0`：将旧动作按同一 32 字节布局写回用户（失败 `EFAULT`）；返回 `Ok(0)`。
  - 当前识别 flags：`SA_ONSTACK=0x0800_0000`、`SA_NODEFER=0x4000_0000`；`handler=0` 为 `SIG_DFL`、`1` 为 `SIG_IGN`；`restorer` 仅保存和回传，信号返回固定使用 HAL 的 `SIGRETURN_TRAMPOLINE_VA`。
- **`sys_rt_sigprocmask`**（`args[0]=how,args[1]=set,args[2]=oldset,args[3]=sigsetsize`）：
  - 要求 `how <= 2` 且 `sigsetsize == 8`，否则 `EINVAL`；
  - 若 `set != 0`：读取用户 8 字节 `u64` LE 屏蔽字（失败 `EFAULT`），否则 `None`；
  - 调用 `process::set_sigprocmask(how, set)?`：`how=0` 阻塞（`old | bits`）、`1` 解除阻塞（`old & !bits`）、`2` 替换；结果清除 `SIGKILL`/`SIGSTOP` 位；返回旧屏蔽字；
  - 若 `oldset != 0`：向该用户地址写 8 字节旧屏蔽字（失败 `EFAULT`）；返回 `Ok(0)`。
- **`sys_rt_sigreturn`**：调用 `process::sigreturn_current()`；从当前进程保存的 `ctx.sp()` 读取 `RT_SIGFRAME_SIZE` 字节并由 HAL `decode_rt_sigframe` 恢复寄存器/PC/信号屏蔽字/altstack；解码失败调用 `exit_current(139)` 并返回 `Ok(0)`；成功设置 `jump_to_user` 返回 `Ok(0)`（详细帧布局与扩展状态校验见 `hal.md`、`task/process.md`）。当前 HAL 的 riscv64/loongarch64 帧大小分别为 1088/576 字节，位于用户栈；恢复后从用户态继续执行。
- **`sys_rt_sigtimedwait`**（`args[0]=set_ptr,args[1]=info,args[2]=timeout_ptr,args[3]=sigsetsize`）：要求 `sigsetsize == 8` 否则 `EINVAL`；读取用户 8 字节 `sigset`（失败 `EFAULT`）；`timeout_ptr == 0` 表示无限等待，否则读取 16 字节 `timespec`（`sec: i64 LE`、`nsec: i64 LE`，失败 `EFAULT`），校验 `sec >= 0 && nsec >= 0 && nsec < 1_000_000_000`（否则 `EINVAL`），换算为毫秒 `sec*1000 + ceil(nsec/1e6)`（饱和）。调用 `process::sigtimedwait_current(set, UserAddr(info), timeout_ms)`：清除集合中的 `SIGKILL`/`SIGSTOP` 位；若已有匹配 pending，取最低信号号清除该 pending 位，若 `info != 0` 向该地址写 128 字节 `siginfo_t`（偏移 0 `si_signo`、8 `si_code`、16 `si_pid`，其余零；`info == 0` 跳过写回），返回信号号；若 `timeout_ms == Some(0)` 无匹配返回 `EAGAIN`；否则置 `WaitingSignal` 并保存集合/`info`/绝对截止毫秒，返回 `0`（调度器在信号到达、`timeout` 到期或信号打断时完成：到达匹配返回信号号并写 `siginfo_t`，超时返回 `EAGAIN`，被其他可投递信号打断返回 `EINTR`）。信号投递时记录 `si_code` 与发送方 `tgid` 到 `sig_codes`/`sig_pids`，并在匹配 `sigwait_set` 时直接完成该等待。
- **`sys_getitimer`**（`args[0]=which,args[1]=curr_value`）：
  - 调用 `process::get_real_timer(args[0] as i32)?`：仅 `which == 0`（`ITIMER_REAL`），否则 `EINVAL`；无当前进程 `EINVAL`；返回 `(interval_us, remaining_us)`；
  - `args[1] == 0` → `EFAULT`；将 32 字节 `struct itimerval`（两个 `timeval` 各 16 字节：`tv_sec: i64 LE`、`tv_usec: i64 LE`；第一个为 interval，第二个为 remaining）写入用户地址（失败 `EFAULT`）；返回 `Ok(0)`。
- **`sys_setitimer`**（`args[0]=which,args[1]=new_value,args[2]=old_value`）：
  - 若 `new_value != 0`：读取 32 字节 `itimerval`（两个 timeval）；私有 `read_timeval` 校验 `sec >= 0 && usec >= 0 && usec < 1_000_000`（否则 `EINVAL`），换算为 microsecond（`sec*1_000_000 + usec`，饱和）；`new = Some((interval_us, value_us))`，否则 `None`（解除/仅查询旧值）；
  - 调用 `process::set_real_timer(which, new)?`：仅 `which==0`；记录 `alarm_interval_us` 与（`value_us != 0` 时）`alarm_next_us = now_us + value_us`，否则 `0`；返回旧 `(interval_us, remaining_us)`；
  - 若 `old_value != 0`：以 `write_itimerval` 写回旧 32 字节；返回 `Ok(0)`。
  - 当前只支持 `ITIMER_REAL`；到期置 `SIGALRM`（默认终止，可被处理函数捕获/忽略，见 `task/process.md`）；interval 非零时周期重装，否则一次性。
- 信号帧布局、默认忽略集合 `{SIGCHLD(17), SIGCONT(18), SIGURG(23), SIGWINCH(28)}`、默认终止与 `SIGKILL` 强制终止、线程组范围强制终止、`rt_sigtimedwait` 等待、`si_code`/`si_pid` 记录、`SIGSEGV` 用户故障投递、`SIGCHLD` 父子通知及 `SIGALRM` 定时语义全部在 `task/process.md` 定义。当前无 `sigaltstack` 系统调用（`altstack` 由 `sigreturn` 恢复保存值）；无信号排队（位图 pending，每信号仅记一次）；无 `SA_RESTART`、无作业停止/继续状态。

## 时间与随机

- **`sys_gettimeofday`**（`args[0]=timeval,args[1]=timezone 忽略`）：`now = current_time_us()`；向 `args[0]` 写 16 字节：偏移 0 `u64 LE now/1_000_000`（秒），偏移 8 `u64 LE now%1_000_000`（微秒）；返回 `Ok(0)`；复制失败 `EFAULT`。
- **`sys_clock_gettime`**（`args[0]=clockid 忽略,args[1]=timespec`）：`now = current_time_us()`；向 `args[1]` 写 16 字节：偏移 0 `u64 LE now/1_000_000`，偏移 8 `u64 LE (now%1_000_000)*1_000`（纳秒）；返回 `Ok(0)`；失败 `EFAULT`。
- **`sys_clock_getres`**（`args[0]=clockid 忽略,args[1]=res`）：向 `args[1]` 写 16 字节：秒 0，纳秒 `1u64 LE`（偏移 8）；返回 `Ok(0)`；失败 `EFAULT`。
- **`sys_clock_nanosleep`**（`args[0]=clockid,args[1]=flags,args[2]=request,args[3]=remain 忽略`）：`clockid` 必须为 `0` 或 `1` 否则 `EINVAL`；从 `args[2]` 读 16 字节（`sec: u64 LE`、`nsec: u64 LE`），读取失败 `EFAULT`；`nsec >= 1_000_000_000` → `EINVAL`；`requested_ms = sec.saturating_mul(1000).saturating_add(nsec.div_ceil(1_000_000))`；若 `flags & 1 != 0`（TIMER_ABSTIME）则 `ms = requested_ms.saturating_sub(current_time_ms())`，否则 `ms = requested_ms`；调用 `process::sleep_current(ms)`；返回 `Ok(0)`。不写回剩余时间；睡眠期间可被信号打断并返回 `EINTR`（由 `interrupt_blocked_proc` 写入保存的 `ctx`）。
- **`sys_nanosleep`**（`args[0]=request,args[1]=remain 忽略`）：从 `args[0]` 读 16 字节（`u64 LE sec/nsec`），失败 `EFAULT`；`nsec >= 1e9` → `EINVAL`；`ms = sec.saturating_mul(1000).saturating_add(nsec.div_ceil(1_000_000))`；`process::sleep_current(ms)`；返回 `Ok(0)`；不写回剩余时间，可返回 `EINTR`。
- **`sys_getrandom`**（`args[0]=buf,args[1]=len,args[2]=flags 忽略`）：私有 `next_random_seed() -> u64`：
  ```rust
  static RANDOM_COUNTER: AtomicU64 = AtomicU64::new(0x243f_6a88_85a3_08d3); // 私有
  // state = counter.fetch_add(0x9e37_79b9_7f4a_7c15, Relaxed)
  //       ^ (current_time_us() as u64).rotate_left(23) ^ 0x9e37_79b9_7f4a_7c15
  // state ^= state >> 30; state = state.wrapping_mul(0xbf58_476d_1ce4_e5b9);
  // state ^= state >> 27; state = state.wrapping_mul(0x94d0_49bb_1331_11eb);
  // return state ^ (state >> 31);
  ```
  随后以 `seed` 的 xorshift64（`<<13`, `>>7`, `<<17`）逐字节填充 256 字节块；循环向 `addr + offset`（`MemoryAddr::checked_add` 失败 `EFAULT`）`copy_to_user` `min(len-offset,256)` 字节；返回 `Ok(len as isize)`；`copy_to_user` 失败 `EFAULT`。伪随机，非硬件熵源。

## 用户/组标识（固定值）

以下处理函数均忽略参数并返回 `Ok(0)`，不保存任何凭据状态：`sys_getuid`、`sys_geteuid`、`sys_getgid`、`sys_getegid`、`sys_setuid`、`sys_setgid`、`sys_setreuid`、`sys_setregid`、`sys_setresuid`、`sys_setresgid`。

## 系统信息与调度参数

- **`sys_uname`**（`args[0]=buf`）：构造 `[0u8; 65*6]`，按 65 字节槽顺序写入字符串（不足补 0）：`"Linux"`、`"sparkle"`、`"6.0.0"`、`"sparkle"`、`ostd::hal::ARCH_NAME`（`"riscv64"` 或 `"loongarch64"`）、`"(none)"`；`copy_to_user` 失败 `EFAULT`；返回 `Ok(0)`。
- **`sys_sysinfo`**（`args[0]=buf`）：构造 112 字节零缓冲：偏移 0 `u64 LE` 为 `current_time_ms()/1000`（uptime 秒）；偏移 32 `u64 LE` `256 * 1024 * 1024`（总内存字节固定 256 MiB）；偏移 40 `u64 LE` `128 * 1024 * 1024`（空闲固定 128 MiB）；偏移 80 `u16 LE` 为 `process_snapshot().len()`（进程数）；偏移 104 `u32 LE` 为 `1`；复制到 `args[0]`（失败 `EFAULT`）；返回 `Ok(0)`。
- **`sys_sched_setparam` / `sys_sched_setscheduler` / `sys_sched_getscheduler` / `sys_sched_setaffinity`**：忽略参数返回 `Ok(0)`（无调度策略/亲和性状态）。
- **`sys_sched_getparam`**（`args[0]=pid 忽略,args[1]=param`）：向 `args[1]` 写 4 字节零（`sched_param` 时间片 0）；返回 `Ok(0)`。
- **`sys_sched_getaffinity`**（`args[0]=pid 忽略,args[1]=cpusetsize,args[2]=mask`）：`size = min(args[1], 128)`；`size == 0` → `EINVAL`；构造 `[0u8; 128]`，`mask[0] = 1`（CPU0）；复制前 `size` 字节到 `args[2]`（失败 `EFAULT`）；返回 `Ok(size as isize)`。
- **`sys_sched_get_priority_max`**：忽略参数返回 `Ok(99)`；**`sys_sched_get_priority_min`**：返回 `Ok(1)`。

## 当前限制与注意事项

- 无凭据/权限检查；无进程组/会话/作业控制（`setsid` 由 `task/api.rs` 处理并返回当前 pid）；`times`/`sysinfo`/`uname` 返回固定或简化信息；`prlimit64` 仅保存 16 项 `(cur, max)`，仅 `RLIMIT_NOFILE` 真正约束 fd 分配，`RLIMIT_STACK` 仅作为默认值保存；`getrusage` 仅写全零；`sched_*` 为占位；`sigaltstack` 未注册；信号仅位图 pending（无排队）；`SA_RESTART` 未实现，阻塞系统调用被信号打断返回 `EINTR`；`execve` 保留 `sig_mask` 并清空处置表/pending/altstack/robust_list/sigwait/poll 状态，使用传入 `envp`（为空时默认 `PATH=/sbin:/usr/sbin:/bin:/usr/bin`）。
- 处理函数通过 `process` 模块和 `crate::mm::{copy_from_user, copy_to_user}` 访问用户内存；复制失败统一 `EFAULT`。
