# 信号、定时器与 futex

[架构总览](../README.md) / [任务子系统](README.md) / 信号与定时

## 信号模型

- 每进程保存 `SigAction { handler, flags, restorer, mask }`：`SIG_DFL = 0`、`SIG_IGN = 1`；识别 `SA_ONSTACK = 0x0800_0000`、`SA_NODEFER = 0x4000_0000`；`restorer` 仅保存/回传。
- 64 位 `sig_mask` 与 `sig_pending` 对应信号 1..64；每信号只有 1 个 pending 位，无排队；同时保存最近的 `sig_codes` / `sig_pids`。
- 默认忽略集合：`SIGCHLD(17)`、`SIGCONT(18)`、`SIGURG(23)`、`SIGWINCH(28)`；其余默认动作终止进程并记录退出码 `sig & 0x7f`。
- `SIGKILL`/`SIGSTOP` 不可捕获或屏蔽；`SIGKILL` 强制终止。
- 支持 altstack 数据与 `SA_ONSTACK`；无独立 `sigaltstack` 系统调用（altstack 由继承/`rt_sigreturn` 恢复）。
- 无 `SA_RESTART`、`sigwaitinfo`、信号队列或作业停止/继续控制；`SIGSTOP` 无独立停止语义。

## 信号接口与投递

| 接口 | 行为 |
| --- | --- |
| `rt_sigaction` | 安装/查询处置；在线程组内广播处置 |
| `rt_sigprocmask` | `how` 0 阻塞、1 解除、2 替换；清除 `SIGKILL`/`SIGSTOP` 位 |
| `rt_sigsuspend` | 要求 `sigsetsize == 8`，读取用户 8 字节 mask 后调用 `sigsuspend_current(mask)`，等待信号并返回 `EINTR` |
| `rt_sigreturn` | 解码 `rt_sigframe`，恢复寄存器、PC、屏蔽字与 altstack |
| `rt_sigtimedwait` | 无匹配时进入 `WaitingSignal`；到期返回 `EAGAIN`；匹配信号清除 pending 并向 `siginfo_t` 写回 signo/code/pid |
| `kill`/`tkill`/`tgkill` | 信号范围 0..64；`sig == 0` 仅探测存在性；非零按目标处置置 pending、忽略或终止；记录 `si_code`（`SI_USER=0`/`SI_TKILL=-6`）与发送方 `tgid`（`si_pid`）；`tgkill` 忽略 tgid 参数 |
| `force_kill_locked` | `SIGKILL` 或默认终止信号终止目标所在线程组 |

投递路径与约束：

- pending 信号在系统调用返回、恢复被抢占/阻塞任务、timer 中断与用户页故障路径按最低信号号投递。
- 投递时在用户栈构造 `rt_sigframe`；若 `SA_ONSTACK` 且 altstack 有效则使用 altstack 顶。
- 帧布局：riscv64 1088 字节（128 + 960），loongarch64 576 字节（128 + 448）；写入 `SignalInfo`（`siginfo_t` 偏移 0/4/8/16 为 signo/errno/code/pid）与 `ucontext`（寄存器、PC、屏蔽字、altstack）。
- 投递后设置 `a0 = signo`、`a1 = frame`、`a2 = ucontext`，`ra` 指向 `SIGRETURN_TRAMPOLINE_VA`；trampoline 执行 `rt_sigreturn` 系统调用。
- 信号来源：
  - `SIGSEGV`：未解析的用户页故障（`handle_user_fault`）置 pending。
  - `SIGCHLD`：子进程退出/被终止时通知父进程；父进程安装非默认/非忽略处理函数或等待 `rt_sigtimedwait` 时置 pending。
  - `SIGALRM`：`ITIMER_REAL` 到期置 pending。
- 信号可打断 `Sleeping`、`WaitingFutex`、`WaitingPipe`、`WaitingPoll`、`WaitingChild`、`WaitingSignal` 等阻塞等待，使阻塞系统调用返回 `EINTR`；`WaitingSignal` 被其他可投递信号打断。
- 不可被信号打断的内核态路径继续保持内核不可抢占模型。

## 定时器

- `getitimer` / `setitimer` 仅支持 `which == 0`（`ITIMER_REAL`），读写 32 字节 `itimerval`（interval 与 value 两个 `timeval`）。
- 到期置 `SIGALRM` pending；interval 非零时周期重装，否则一次性。
- 未注册独立 `alarm` 系统调用（通常由 `setitimer` 实现）。
- `nanosleep` / `clock_nanosleep`：将当前进程置为 `Sleeping` 并记录唤醒时间；支持 `TIMER_ABSTIME`；可被信号打断返回 `EINTR`。
- `clock_gettime` / `gettimeofday` / `times` / `sysinfo` 基于 HAL 单调时钟返回时间或固定内存信息。
- 不支持 `ITIMER_VIRTUAL` / `ITIMER_PROF`。
- 到期检查由 `expire_timers_locked` 通过局部 `LazyClock` 按需读取一次时钟；`rearm_timer` 在无截止且无可投递 pending 信号时不读取时钟并解除 timer 装载；timer 中断编程与调度片 tick 见 [调度](scheduling.md#supervisor-timer-与用户态抢占)。

## futex 与 robust list

- 支持 `FUTEX_WAIT`：读取用户 `u32` 比较期望值；不等返回 `EAGAIN`，超时返回 `ETIMEDOUT`。
- 支持 `FUTEX_WAKE`、`FUTEX_WAIT_BITSET`、`FUTEX_WAKE_BITSET`、`FUTEX_REQUEUE`/`FUTEX_CMP_REQUEUE` 的最小实现。
- 等待任务进入 `WaitingFutex`；唤醒、超时或信号打断后重新入队。
- 网络阻塞重试复用 `WaitingFutex` 与 `net::WAKE_ID`，正常唤醒后回退 `sepc` 重试系统调用，信号打断返回 `EINTR`。
- `set_robust_list` 接受 24 字节头；退出时遍历最多 128 项，对匹配当前 tid 的 futex 置 `FUTEX_OWNER_DIED`，并在原 `FUTEX_WAITERS` 置位时唤醒。
- 未实现优先级继承与 bitset 掩码精确匹配等完整语义。

## `prlimit64`

- 维护 16 项 rlimit；默认 `RLIMIT_STACK = (8 MiB, ∞)`，`RLIMIT_NOFILE = (1024, 1024)`。
- 仅 `RLIMIT_NOFILE` 约束 fd 分配（同时受 `MAX_FDS = 1024` 硬上限限制）。

## 相关接口

- [kernel/task/api.md](../../interface/kernel/task/api.md)
- [kernel/task/process.md](../../interface/kernel/task/process.md)
- [ostd/hal/mod.md](../../interface/ostd/hal/mod.md)（信号帧数据类型）
- [HAL riscv64](../hal/riscv64.md) / [HAL loongarch64](../hal/loongarch64.md)（信号帧布局）
- [已知限制](../limits.md)
