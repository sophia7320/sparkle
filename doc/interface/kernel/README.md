# `kernel` 接口文档

本目录描述 `sparkle-kernel`（库名 `sparkle_kernel`）在 `master 0bf9eba` 下的对外与内核内部接口。所有签名使用 `no_std` Rust，代码标识符与类型名为英文，说明为中文。`ostd` 侧接口见 `../ostd/`；本目录只覆盖 `kernel/src/**` 及其直接依赖的既有 `ostd`/`virtio` 接口契约。

## 文件索引

| 路径 | 覆盖源文件 |
| --- | --- |
| [lib.md](lib.md) | `kernel/src/lib.rs`、`kernel/src/main.rs` |
| [logging.md](logging.md) | `kernel/src/logging.rs` |
| [panic.md](panic.md) | `kernel/src/panic.rs` |
| [trap.md](trap.md) | `kernel/src/trap.rs` |
| [driver/virtio.md](driver/virtio.md) | `kernel/src/driver/mod.rs`、`driver/virtio/{mod,mmio,pci}.rs` |
| [fs/mod.md](fs/mod.md) | `kernel/src/fs/mod.rs` |
| [fs/vfs.md](fs/vfs.md) | `kernel/src/fs/vfs.rs` |
| [fs/ext4.md](fs/ext4.md) | `kernel/src/fs/ext4.rs` |
| [fs/api.md](fs/api.md) | `kernel/src/fs/api.rs` |
| [fs/fs_impls.md](fs/fs_impls.md) | `kernel/src/fs/fs_impls/*.rs` |
| [hal.md](hal.md) | `kernel/src/hal/mod.rs`、`hal/api.rs` |
| [mm.md](mm.md) | `kernel/src/mm/mod.rs`、`mm/api.rs` |
| [net/mod.md](net/mod.md) | `kernel/src/net/mod.rs` |
| [net/api.md](net/api.md) | `kernel/src/net/api.rs` |
| [sync.md](sync.md) | `kernel/src/sync/mod.rs`、`sync/api.rs` |
| [syscall.md](syscall.md) | `kernel/src/syscall/mod.rs`、`syscall/api.rs`、`syscall-macros/src/lib.rs` |
| [task/mod.md](task/mod.md) | `kernel/src/task/mod.rs` |
| [task/init.md](task/init.md) | `kernel/src/task/init.rs` |
| [task/elf.md](task/elf.md) | `kernel/src/task/elf.rs` |
| [task/process.md](task/process.md) | `kernel/src/task/process.rs` |
| [task/api.md](task/api.md) | `kernel/src/task/api.rs` |

## 模块边界与可见性

`kernel/src/lib.rs` 声明：

- 公开模块：`driver`、`fs`、`hal`、`logging`、`mm`、`net`、`task`。
- 私有模块：`panic`、`sync`、`syscall`、`trap`；`task::process` 为 `pub(crate)`，`task::elf` 为私有模块，仅供内核 crate 内部使用。
- 内核 crate 不使用 `unsafe` 块；仅入口符号使用 `#[unsafe(no_mangle)]` 属性（`kernel_main`、`sparkle_syscall_dispatch`、`__sparkle_trap_rust`）。硬件、页表、trap 现场保存与 DMA/MMIO 的 `unsafe` 封装全部位于 `ostd`。

内核内部错误类型以 `Option<T>`、`bool` 或 `Result<T, crate::syscall::Errno>` 为主；`fs::ext4::mount` 使用 `ext4_view::Ext4Error`；系统调用统一返回 `SyscallResult = Result<isize, Errno>`。

## 系统调用架构

`kernel/src/syscall/mod.rs` 提供 `SyscallArgs`、负数风格 `Errno` 与 C-ABI 入口 `sparkle_syscall_dispatch`。各子系统 `api` 模块通过 `sparkle_syscall_macros` 的 `#[syscall_api]` + `#[syscall(Name, Num)]` 生成模块内 `Syscall` 枚举与 `dispatch` 函数；`net::api::dispatch` 为手工分派；`hal::api` 为空模块。`syscall::dispatch` 按固定顺序链式调用各子系统 `dispatch`：

```text
net::api::dispatch
  -> fs::api::dispatch
  -> mm::api::dispatch
  -> task::api::dispatch
  -> hal::api::dispatch
  -> sync::api::dispatch
  -> syscall::api::dispatch
  -> Err(Errno::ENOSYS)
```

优先级规则：

- `net::api::dispatch` 先拦截编号 `25`、`57`、`63`、`64`、`72`、`157`、`165`、`198`、`200`–`212`、`242`（`202` 与 `242` 共用 accept 处理）。其中 `25`/`57`/`63`/`64`（`fcntl`/`close`/`read`/`write`）仅对 `FdKind::Socket` 且 `write_id` 位于 net token 范围（`0x4000_0000..0x4400_0000`）的 fd 返回结果；其他 fd 返回 `None` 交由 `fs::api` 处理。`net::api` 的 `fcntl` 对 net socket 的 `0`/`1030` 命令也返回 `None`，交由 `fs::api` 执行 `F_DUPFD` 语义。
- `net::api::dispatch` 对上述四个 fd 操作编号以外的其他子系统编号直接返回 `None`。
- 同一编号在 `fs`/`mm`/`task`/`sync`/`syscall` 宏生成的枚举中唯一；仅 `25`/`57`/`63`/`64` 同时出现在 `fs::api` 与 `net::api` 手工分派中，且由上述 fd 类型规则决定归属。
- `hal::api` 生成空 `Syscall` 枚举与恒返回 `None` 的 `dispatch`。
- 未命中任何子系统或编号超出 `u16`：`sparkle_syscall_dispatch` 返回 `Errno::ENOSYS.as_isize()`（负数）。

### 系统调用映射表

#### `fs::api`（38 个）

| 编号 | 变体 / 处理函数 | 编号 | 变体 / 处理函数 |
| --- | --- | --- | --- |
| 17 | `GetCwd` / `sys_getcwd` | 23 | `Dup` / `sys_dup` |
| 24 | `Dup3` / `sys_dup3` | 25 | `Fcntl` / `sys_fcntl` |
| 29 | `Ioctl` / `sys_ioctl` | 34 | `MkdirAt` / `sys_mkdirat` |
| 35 | `UnlinkAt` / `sys_unlinkat` | 38 | `RenameAt` / `sys_renameat` |
| 39 | `Umount2` / `sys_umount2` | 40 | `Mount` / `sys_mount` |
| 43 | `Statfs` / `sys_statfs` | 44 | `Fstatfs` / `sys_fstatfs` |
| 45 | `Truncate` / `sys_truncate` | 46 | `Ftruncate` / `sys_ftruncate` |
| 48 | `FaccessAt` / `sys_faccessat` | 49 | `Chdir` / `sys_chdir` |
| 56 | `OpenAt` / `sys_openat` | 57 | `Close` / `sys_close` |
| 59 | `Pipe2` / `sys_pipe2` | 61 | `GetDents64` / `sys_getdents64` |
| 62 | `Lseek` / `sys_lseek` | 63 | `Read` / `sys_read` |
| 64 | `Write` / `sys_write` | 66 | `Writev` / `sys_writev` |
| 67 | `Pread64` / `sys_pread64` | 68 | `Pwrite64` / `sys_pwrite64` |
| 73 | `Ppoll` / `sys_ppoll` | 78 | `Readlinkat` / `sys_readlinkat` |
| 79 | `NewFstatat` / `sys_newfstatat` | 80 | `Fstat` / `sys_fstat` |
| 82 | `Fsync` / `sys_fsync` | 83 | `Fdatasync` / `sys_fdatasync` |
| 88 | `UtimensAt` / `sys_utimensat` | 199 | `SocketPair` / `sys_socketpair` |
| 276 | `RenameAt2` / `sys_renameat2` | 291 | `Statx` / `sys_statx` |
| 439 | `FaccessAt2` / `sys_faccessat2` | 227 | `Msync` / `sys_msync` |

#### `mm::api`（4 个）

| 编号 | 变体 / 处理函数 | 编号 | 变体 / 处理函数 |
| --- | --- | --- | --- |
| 214 | `Brk` / `sys_brk` | 215 | `Munmap` / `sys_munmap` |
| 222 | `Mmap` / `sys_mmap` | 226 | `Mprotect` / `sys_mprotect` |

#### `task::api`（47 个）

| 编号 | 变体 / 处理函数 | 编号 | 变体 / 处理函数 |
| --- | --- | --- | --- |
| 93 | `Exit` / `sys_exit` | 94 | `ExitGroup` / `sys_exit_group` |
| 96 | `SetTidAddress` / `sys_set_tid_address` | 99 | `SetRobustList` / `sys_set_robust_list` |
| 101 | `Nanosleep` / `sys_nanosleep` | 102 | `Getitimer` / `sys_getitimer` |
| 103 | `Setitimer` / `sys_setitimer` | 113 | `ClockGettime` / `sys_clock_gettime` |
| 114 | `ClockGetres` / `sys_clock_getres` | 115 | `ClockNanosleep` / `sys_clock_nanosleep` |
| 118 | `SchedSetParam` / `sys_sched_setparam` | 119 | `SchedSetScheduler` / `sys_sched_setscheduler` |
| 120 | `SchedGetScheduler` / `sys_sched_getscheduler` | 121 | `SchedGetParam` / `sys_sched_getparam` |
| 122 | `SchedSetAffinity` / `sys_sched_setaffinity` | 123 | `SchedGetAffinity` / `sys_sched_getaffinity` |
| 124 | `SchedYield` / `sys_sched_yield` | 125 | `SchedGetPriorityMax` / `sys_sched_get_priority_max` |
| 126 | `SchedGetPriorityMin` / `sys_sched_get_priority_min` | 129 | `Kill` / `sys_kill` |
| 130 | `Tkill` / `sys_tkill` | 131 | `Tgkill` / `sys_tgkill` |
| 134 | `RtSigaction` / `sys_rt_sigaction` | 135 | `RtSigprocmask` / `sys_rt_sigprocmask` |
| 139 | `RtSigreturn` / `sys_rt_sigreturn` | 143 | `SetReGid` / `sys_setregid` |
| 144 | `SetGid` / `sys_setgid` | 145 | `SetReUid` / `sys_setreuid` |
| 146 | `SetUid` / `sys_setuid` | 147 | `SetResUid` / `sys_setresuid` |
| 149 | `SetResGid` / `sys_setresgid` | 153 | `Times` / `sys_times` |
| 160 | `Uname` / `sys_uname` | 169 | `GetTimeOfDay` / `sys_gettimeofday` |
| 172 | `GetPid` / `sys_getpid` | 173 | `GetPpid` / `sys_getppid` |
| 174 | `GetUid` / `sys_getuid` | 175 | `GetEuid` / `sys_geteuid` |
| 176 | `GetGid` / `sys_getgid` | 177 | `GetEgid` / `sys_getegid` |
| 178 | `GetTid` / `sys_gettid` | 179 | `Sysinfo` / `sys_sysinfo` |
| 220 | `Clone` / `sys_clone` | 221 | `Execve` / `sys_execve` |
| 260 | `Wait4` / `sys_wait4` | 261 | `Prlimit64` / `sys_prlimit64` |
| 278 | `GetRandom` / `sys_getrandom` | | |

#### `sync::api`（1 个）、`syscall::api`（1 个）与 `net::api`（18 个宏外编号）

| 子系统 | 编号 | 名称 / 处理函数 | 说明 |
| --- | --- | --- | --- |
| `sync` | 98 | `Futex` / `sys_futex` | `FUTEX_WAIT/WAKE/WAIT_BITSET/WAKE_BITSET/REQUEUE/CMP_REQUEUE` 最小实现 |
| `syscall` | 116 | `Syslog` / `sys_syslog` | 固定返回控制码 |
| `net` | 72 | `pselect6` | `pselect6_impl` |
| `net` | 157 | `setsid` | `setsid_impl` |
| `net` | 165 | `getrusage` | `getrusage_impl` |
| `net` | 198 | `socket` | `socket_impl` |
| `net` | 200 | `bind` | `bind_impl` |
| `net` | 201 | `listen` | `listen_impl` |
| `net` | 202 | `accept` | `accept_impl` |
| `net` | 203 | `connect` | `connect_impl` |
| `net` | 204 | `getsockname` | `getsockname_impl` |
| `net` | 205 | `getpeername` | `getpeername_impl` |
| `net` | 206 | `sendto` | `sendto_impl` |
| `net` | 207 | `recvfrom` | `recvfrom_impl` |
| `net` | 208 | `setsockopt` | `setsockopt_impl` |
| `net` | 209 | `getsockopt` | `getsockopt_impl` |
| `net` | 210 | `shutdown` | `shutdown_impl` |
| `net` | 211 | `sendmsg` | `sendmsg_impl` |
| `net` | 212 | `recvmsg` | `recvmsg_impl` |
| `net` | 242 | `accept4` | 复用 `accept_impl`（忽略 flags） |
| `net`（前置拦截） | 25 / 57 / 63 / 64 | `fcntl` / `close` / `read` / `write` | 仅 net socket token 归属网络栈，否则回落 `fs::api` |

合计独立编号 109 个；`net::api` 的 18 个宏外编号与 `fs`/`mm`/`task`/`sync`/`syscall` 的 91 个宏生成编号无重复，`25/57/63/64` 的归属由 fd 类型决定。`hal::api` 不注册任何编号。

## 锁顺序与并发不变量

内核单 hart 协作调度，所有全局锁为忙等自旋锁（`ostd::sync::Mutex`）：

- 全局状态锁：`TASK_MANAGER`（`task/process.rs`）、`VFS`（`fs/vfs.rs`）、`NET`（`net/mod.rs`）。
- 每地址空间锁：`SharedSpaceInner.mm`（`Mutex<MmState>`）与 `SharedSpaceInner.space`（`Mutex<AddressSpace>`），固定获取顺序为 `mm -> space`；`SharedSpace::with_user_read`/`with_user_write` 在持有 `mm` 和 `space` 时映射延迟页，随后释放 `mm`、保持 `space` 锁调用 `AddressSpace::with_user_*` 闭包。
- 全局锁顺序：`NET` 可进入 `VFS`（`pselect6_impl` 的管道就绪闭包在 `with_net` 内调用 `Vfs::pipe_poll`）与 `TASK_MANAGER`（`has_pipe_writer`/`futex_wake`/`alloc_fd`）；`VFS` 可进入 `TASK_MANAGER`（`ProcFs` 在 `with_vfs` 锁内调用 `process_snapshot`/`current_pid_value`/`process_exists`）；`TASK_MANAGER` 可进入 `SharedSpace`（`mm -> space`）。不存在持有 `TASK_MANAGER` 时获取 `VFS`/`NET`，或持有 `VFS` 时获取 `NET` 的路径；`TASK_MANAGER` 相关函数在进入 VFS/网络处理前先释放任务锁（`execve_current` 在加载新镜像前读 VFS，`wake_pipe_readers`/`wake_pipe_writers` 在释放任务锁后操作 VFS/唤醒，`mmap_current` 先释放任务锁再读文件）。因此允许链为 `NET -> VFS -> TASK_MANAGER -> SharedSpace(mm -> space)` 与 `NET -> TASK_MANAGER -> SharedSpace(mm -> space)`。
- 闭包限制：`with_vfs`、`with_net`、`with_current_process`、`AddressSpace::with_user_*` 的闭包在自旋锁持有期间执行，不得阻塞、睡眠或执行重 CPU 计算；`AddressSpace::with_user_*` 还持有内容页帧锁（见 `ostd` 文档）。
- 调度器 `finish_syscall`/`handle_timer_interrupt` 在释放 `TASK_MANAGER` 锁后才调用 `ostd::hal::busy_wait_ms` 等待最近的 alarm/sleep/futex/poll 截止时间、`ClosedEvents::wake` 唤醒等待者与 `rearm_timer` 重装 HAL 定时器；等待期间无任何全局锁。`rearm_timer` 在锁外调用 `ostd::hal::{set_next_timer_after_us, acknowledge_timer_interrupt}`；`start_init` 调用 `ostd::hal::enable_timer_interrupt()` 启用 supervisor timer。

## 当前实现限制与已知捷径

- 源码中的显式捷径注释仅两处，保持原文语义：
  - `fs/api.rs` `ftruncate_impl`：`shortcut: unlinked path-backed fd cannot resize data, accept for compatibility until inode refs`（路径不再存在时返回成功但不改变数据）。
  - `task/process.rs` `mmap_current`：`shortcut: unlinked open file mmap falls back to zero pages until inode refs`（文件路径不存在时按匿名零页映射）。
- 文件描述符按路径字符串标识而非 inode 对象，因此 `dup`/`dup2`/`fork` 复制路径与偏移而非共享文件对象；`SocketPair` 使用管道队列实现为流式 socketpair。`ppoll` 按 `pipe_poll` 消费管道/socketpair 可读、可写与 HUP/ERR/NVAL 就绪，并支持 `timespec` 超时与 `WaitingPoll` 阻塞；`pselect6` 对管道/socketpair 使用同样 `pipe_poll` 就绪检查，对其他 fd 与 socketpair 以外的 `Other` fd（普通文件/stdin/stdout/stderr）请求即就绪；`ppoll` 对 net socket 与普通文件仍按 `events & (POLLIN|POLLOUT)` 处理（未接入 net socket 可读/可写状态），`pselect6` 对 net socket 使用 `socket_readable`/`socket_writable`；两者均不处理 sigmask、except 监控或真实文件状态；`pselect6` 忽略 fd 错误（只不置位）。`ppoll` 使用 `WaitingPoll` + `poll_active`/`poll_deadline_ms`；`pselect6` 复用 `WaitingFutex + net::WAKE_ID` 重试（`block_retry_until`）并共享 `poll_active`/`poll_deadline_ms`；`NetState.select_deadlines`/`wait_args` 字段保留但当前未被读写。
- 信号已实现：`rt_sigaction`/`rt_sigprocmask`/`rt_sigreturn`、`getitimer`/`setitimer`（仅 `ITIMER_REAL`）及 `kill`/`tkill`/`tgkill` 信号投递；每进程 `[SigAction; 65]`、`sig_mask`、`sig_pending` 位图、`altstack` 与 `alarm_*` 字段；信号投递经 HAL `encode_rt_sigframe`/`decode_rt_sigframe`，`load_elf` 为每个新地址空间映射 `SIGRETURN_TRAMPOLINE_VA` 页（`SIGRETURN_TRAMPOLINE_BYTES`，R+X）。`SIGCHLD` 仅在父进程显式设置非默认/非忽略处理器时置 pending；`SIGSEGV` 由用户页故障路径投递；`SIGALRM` 由 `ITIMER_REAL` 到期置 pending；`rt_sigreturn` 解码失败退出码 139。限制：无信号排队（单 pending 位/信号）、无 `sigaltstack` 系统调用、无 `SA_RESTART`（阻塞路径被信号打断返回 `EINTR`）、无作业停止/继续状态（`SIGSTOP` 默认按终止处理）、`fatal` 集合 `{4,7,8,11}` 绕过忽略分支（显式 `SIG_IGN` 仍进入信号帧路径）、`restorer` 字段仅保存/回传、`execve` 保留 `sig_mask` 且不清 `alarm_*`。
- 定时器已接入：`start_init` 启用 supervisor timer；`rearm_timer` 在 alarm/sleep/futex/poll 截止时间中选择最近值调用 `set_next_timer_after_us`；`handle_timer_interrupt` 确认中断、处理 `ITIMER_REAL`/睡眠/futex/poll 超时、投递 pending 信号并可抢占用户态进程；`trap.rs` 首先处理 `is_timer_interrupt()`。调度器仍可由 `finish_syscall` 在无就绪任务时用 `busy_wait_ms` 等待最近截止时间；无 SMP/内核抢占，无 `ITIMER_VIRTUAL`/`ITIMER_PROF`。
- 网络为纯内存 loopback IPv4/IPv6 TCP/UDP 实现（每 socket `VecDeque` 队列），`driver::probe_net` 仅完成 virtio-net 设备探测、特性协商与队列配置，不接入 `kernel::net` 栈；无真实网卡收发。
- 无凭据模型：`getuid/geteuid/getgid/getegid` 恒返回 0，`set*uid/set*gid` 返回 0 且不保存状态；无权限检查；无进程组/会话/作业控制状态（`setsid` 返回当前 pid），无 `fork` 专用编号（统一 `clone`）；`exit_group` 不终止同线程组其他线程。

> 本文档对应 master `0bf9eba` 的源码；后续 kernel 接口变更应以新源码重新核对并同步本目录中的签名与语义。
