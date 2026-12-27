# `kernel` 接口文档

本目录描述 `sparkle-kernel`（库名 `sparkle_kernel`）当前源码的对外与内核内部接口。所有签名使用 `no_std` Rust，代码标识符与类型名为英文，说明为中文。`ostd` 侧接口见 `../ostd/`；本目录覆盖 `kernel/src/**` 及其直接依赖的既有 `ostd`/`virtio` 接口契约。行为与架构背景见 [../../architecture/README.md](../../architecture/README.md)。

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
| [fs/fd.md](fs/fd.md) | `kernel/src/fs/fd.rs` |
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
- `fs` 公开子模块：`api`、`fd`、`fs_impls`、`vfs`；`mount` 重导出 `ext4::mount`。
- 私有模块：`panic`、`sync`、`syscall`、`trap`；`task::process` 为 `pub(crate)`，`task::elf` 为私有模块，仅供内核 crate 内部使用。
- 内核 crate 不使用 `unsafe` 块；仅入口符号使用 `#[unsafe(no_mangle)]` 属性（`kernel_main`、`sparkle_syscall_dispatch`、`__sparkle_trap_rust`）。硬件、页表、trap 现场保存与 DMA/MMIO 的 `unsafe` 封装全部位于 `ostd`。

内核内部错误类型以 `Option<T>`、`bool` 或 `Result<T, crate::syscall::Errno>` 为主；`fs::ext4::mount` 使用 `ext4_view::Ext4Error`；系统调用统一返回 `SyscallResult = Result<isize, Errno>`。

## 系统调用架构

`kernel/src/syscall/mod.rs` 提供 `SyscallArgs`、负数风格 `Errno` 与 C-ABI 入口 `sparkle_syscall_dispatch`。各子系统 `api` 模块通过 `sparkle_syscall_macros` 的 `#[syscall_api]` + `#[syscall(Name, Num)]` 生成模块内 `Syscall` 枚举与 `dispatch` 函数；`net::api::dispatch` 为手工分派；`hal::api` 为空模块。`syscall::dispatch` 按固定顺序链式调用各子系统 `dispatch`：

```text
fs::api::dispatch
  -> net::api::dispatch
  -> mm::api::dispatch
  -> task::api::dispatch
  -> hal::api::dispatch
  -> sync::api::dispatch
  -> syscall::api::dispatch
  -> Err(Errno::ENOSYS)
```

优先级与归属规则：

- `fs::api::dispatch` 处理 41 个编号，包括全部 fd 操作、路径/文件元数据操作、时间戳更新、`readv(65)`/`writev(66)`、`socket(198)` 包装（转发 `net::api::dispatch(198)` 并应用 `SOCK_CLOEXEC`/`SOCK_NONBLOCK`）、`socketpair(199)`、`pselect6(72)` 与 `ppoll(73)`；fd 槽表、共享打开文件描述、关闭/复制/fcntl 与就绪判定由 `fs::fd` 实现（见 `fs/fd.md`）。
- `net::api::dispatch` 手工处理 15 个 socket 编号 `{198, 200..212, 242}`（`202` 与 `242` 共用 accept 处理）；其中 198 在中央分派中先命中 `fs::api` 的包装，`fs::fd` 通过 `net::api` 的 `pub(crate)` 辅助函数访问 socket 状态。
- `mm::api` 处理 13 个编号（`Brk 214`/`Munmap 215`/`Mmap 222`/`Mprotect 226`、`Mlock 228`/`Munlock 229`/`Mlockall 230`/`Munlockall 231`/`Mlock2 284` 与 SysV 共享内存 `Shmget 194`/`Shmctl 195`/`Shmat 196`/`Shmdt 197`）；`task::api` 处理 52 个（含 `RtSigsuspend 133`、`RtSigtimedwait 137`、`Prlimit64 261`、`GetRandom 278`、`setsid(157)`、`getrusage(165)`）；`hal::api` 生成空 `Syscall` 枚举与恒返回 `None` 的 `dispatch`。
- 各子系统分派注册项共 123 项（41 + 15 + 13 + 52 + 1 + 1），覆盖 122 个独立编号；`198` 由 `fs::api` 包装与 `net::api` 分派共享，`net` 的 `202`/`242` 共用 `accept_impl`，因此不同处理函数为 122 个（`fs` 41 + `net` 14 + `mm` 13 + `task` 52 + `sync` 1 + `syscall` 1）。其余子系统编号互不重复；未命中任何子系统或编号超出 `u16`：`sparkle_syscall_dispatch` 返回 `Errno::ENOSYS.as_isize()`（负数）。

### 系统调用映射表

#### `fs::api`（41 个）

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
| 64 | `Write` / `sys_write` | 65 | `Readv` / `sys_readv` |
| 66 | `Writev` / `sys_writev` | 67 | `Pread64` / `sys_pread64` |
| 68 | `Pwrite64` / `sys_pwrite64` | 72 | `Pselect6` / `sys_pselect6` |
| 73 | `Ppoll` / `sys_ppoll` | 78 | `Readlinkat` / `sys_readlinkat` |
| 79 | `NewFstatat` / `sys_newfstatat` | 80 | `Fstat` / `sys_fstat` |
| 82 | `Fsync` / `sys_fsync` | 83 | `Fdatasync` / `sys_fdatasync` |
| 88 | `UtimensAt` / `sys_utimensat` | 198 | `Socket` / `sys_socket` |
| 199 | `SocketPair` / `sys_socketpair` | 227 | `Msync` / `sys_msync` |
| 276 | `RenameAt2` / `sys_renameat2` | 291 | `Statx` / `sys_statx` |
| 439 | `FaccessAt2` / `sys_faccessat2` | | |

#### `mm::api`（13 个）

| 编号 | 变体 / 处理函数 | 编号 | 变体 / 处理函数 |
| --- | --- | --- | --- |
| 194 | `Shmget` / `sys_shmget` | 195 | `Shmctl` / `sys_shmctl` |
| 196 | `Shmat` / `sys_shmat` | 197 | `Shmdt` / `sys_shmdt` |
| 214 | `Brk` / `sys_brk` | 215 | `Munmap` / `sys_munmap` |
| 222 | `Mmap` / `sys_mmap` | 226 | `Mprotect` / `sys_mprotect` |
| 228 | `Mlock` / `sys_mlock` | 229 | `Munlock` / `sys_munlock` |
| 230 | `Mlockall` / `sys_mlockall` | 231 | `Munlockall` / `sys_munlockall` |
| 284 | `Mlock2` / `sys_mlock2` | | |

#### `task::api`（52 个）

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
| 139 | `RtSigreturn` / `sys_rt_sigreturn` | 143 | `SetReGid` / `sys_setregid` |
| 144 | `SetGid` / `sys_setgid` | 145 | `SetReUid` / `sys_setreuid` |
| 146 | `SetUid` / `sys_setuid` | 147 | `SetResUid` / `sys_setresuid` |
| 149 | `SetResGid` / `sys_setresgid` | 153 | `Times` / `sys_times` |
| 157 | `Setsid` / `sys_setsid` | 160 | `Uname` / `sys_uname` |
| 165 | `Getrusage` / `sys_getrusage` | 169 | `GetTimeOfDay` / `sys_gettimeofday` |
| 172 | `GetPid` / `sys_getpid` | 173 | `GetPpid` / `sys_getppid` |
| 174 | `GetUid` / `sys_getuid` | 175 | `GetEuid` / `sys_geteuid` |
| 176 | `GetGid` / `sys_getgid` | 177 | `GetEgid` / `sys_getegid` |
| 178 | `GetTid` / `sys_gettid` | 179 | `Sysinfo` / `sys_sysinfo` |
| 220 | `Clone` / `sys_clone` | 221 | `Execve` / `sys_execve` |
| 260 | `Wait4` / `sys_wait4` | 261 | `Prlimit64` / `sys_prlimit64` |
| 278 | `GetRandom` / `sys_getrandom` | — | — |
| | | | |

#### `sync::api`（1 个）、`syscall::api`（1 个）与 `net::api`（15 个）

| 子系统 | 编号 | 名称 / 处理函数 | 说明 |
| --- | --- | --- | --- |
| `sync` | 98 | `Futex` / `sys_futex` | `FUTEX_WAIT/WAKE/WAIT_BITSET/WAKE_BITSET/REQUEUE/CMP_REQUEUE` 最小实现 |
| `syscall` | 116 | `Syslog` / `sys_syslog` | 固定返回控制码 |
| `net` | 198 | `socket` | `socket_impl`（经 `fs::api::sys_socket` 包装） |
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

模块分派注册项共 123 项（41 + 15 + 13 + 52 + 1 + 1），其中 `198` 由 `fs::api` 的 `sys_socket` 包装与 `net::api` 分派共享，`202`/`242` 共用 `accept_impl`，覆盖 122 个独立编号、对应 122 个不同处理函数；`hal::api` 不注册任何编号。`25/57/63/64`（fcntl/close/read/write）与其他 fd 操作仅由 `fs::api` 经 `fs::fd` 分派，`net::api` 不再前置拦截。

## 锁顺序与并发不变量

内核单 hart 协作调度，全局锁与子系统锁为忙等自旋锁（`ostd::sync::Mutex`）：

- 全局状态锁：`TASK_MANAGER`（`task/process.rs`）、`NET`（`net/mod.rs`）；VFS 全局对象为一次性 `spin::Once<Box<dyn Vfs>>`，无全局 VFS 锁。
- fd/文件描述锁（`fs/fd.rs`）：全局 `OPEN_DESCRIPTIONS`；每 `FileDescription` 的 `inner: Mutex<FileDescInner>`；每脱链快照 `DetachedFile` 的 `Mutex<DetachedFile>`；每 `FdTable` 的 `slots: Arc<Mutex<Vec<Option<FdSlot>>>>`（`FdSlot { object, cloexec }`）。
- 每地址空间锁：`SharedSpaceInner.mm`（`Mutex<MmState>`）与 `SharedSpaceInner.space`（`Mutex<AddressSpace>`），固定获取顺序为 `mm -> space`；`SharedSpace::with_user_read`/`with_user_write` 在持有 `mm` 和 `space` 时映射延迟页，随后释放 `mm`、保持 `space` 锁调用 `AddressSpace::with_user_*` 闭包。
- 描述/组件锁顺序允许链：
  - `FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER`（`FileDescription` 的 `metadata`/`lseek`/读写/截断/mmap 在持有 inner 时调用 `with_vfs`；`RootFs` 按路径锁 root/procfs/devfs/shm 之一，`ProcFs` 在 procfs 锁内读取任务表）；
  - `FileDescription.inner -> DetachedFile`（脱链描述访问共享数据/元数据）；
  - `TASK_MANAGER -> FdTable.slots`（`Process.fds` 的分配/查找/关闭/排空/扫描均在任务锁内或通过 `with_current_process` 进行）；
  - `NET -> TASK_MANAGER -> FdTable.slots`（`net` 闭包调用 `has_pipe_writer`、`fd::alloc_current`、`wake_net`/`prune_dead` 等；当前 `net` 闭包不调用 VFS）；
  - `ProcFs -> TASK_MANAGER`（`RootFs` 持有 procfs 组件锁时读取任务表）。
- `OPEN_DESCRIPTIONS` 不与 `FileDescription.inner` 或全局锁嵌套持有：`detach_path`/`rename_path` 先释放登记表锁再锁描述 inner，描述方法不获取登记表锁；`FdTable.slots` 方法不调用描述/全局锁。`CloseEvents::wake` 必须在释放 `TASK_MANAGER` 后调用；其内部可依次唤醒管道（`wake_pipe_*` -> `RootFs 组件锁`/`TASK_MANAGER`）、清理 net socket（`NET`）、调用 `net::wake_net()`（`TASK_MANAGER`）。当前不存在持有 `TASK_MANAGER` 再获取 `RootFs 组件锁`/`NET` 或 `FileDescription.inner` 的路径；`TASK_MANAGER` 相关函数在进入 VFS/网络处理前先释放任务锁（`execve_current` 读 VFS，`mmap_current` 释放任务锁后调用 `desc.mmap_data()`，`getdents64` 持有任务锁时仅调用 `SharedSpace::with_user_write`，`exit_current`/`kill_pid` 在锁外 `CloseEvents::wake`）。
- 闭包限制：`with_vfs` 本身不持锁，但其闭包内调用的 `RootFs` 路由与组件方法会持有对应组件/缓存自旋锁；`with_net`、`with_current_process`、`FileDescription` 方法、`FdTable` 方法与 `AddressSpace::with_user_*` 的闭包同样在自旋锁持有期间执行，不得阻塞、睡眠或执行重 CPU 计算；`AddressSpace::with_user_*` 还持有内容页帧锁（见 `ostd` 文档）。
- 调度器 `finish_syscall`/`handle_timer_interrupt` 在释放 `TASK_MANAGER` 锁后才调用 `ostd::hal::busy_wait_ms` 等待最近的 alarm/sleep/futex/poll 截止时间、`CloseEvents::wake`/`wake_net` 唤醒等待者与 `rearm_timer` 重装 HAL 定时器；等待期间无任何全局锁。`rearm_timer` 在锁外调用 `ostd::hal::{set_next_timer_after_us, acknowledge_timer_interrupt}`；`start_init` 调用 `ostd::hal::enable_timer_interrupt()` 启用 supervisor timer。

## 当前实现限制与已知捷径

- 当前 `kernel/src` 源码中没有 `shortcut:` 注释；未链接打开文件的读写/截断/mmap 不再回退零页或静默成功，而是由 `fs::fd` 的 `FileDescription` 脱链快照处理。
- 文件描述符采用 `FdTable` + `FileObject` + 共享 `FileDescription` 模型：每进程硬上限 `MAX_FDS = 1024`，实际分配受 `RLIMIT_NOFILE` 约束；每槽为 `FdSlot { object, cloexec }`；`dup`/`dup3`/`fork`（未置 `CLONE_FILES`）复制槽位（含 `cloexec`）并共享打开文件描述（偏移/访问模式/标志/路径或脱链目标）；`CLONE_FILES` 共享同一 `FdTable` 槽表；`openat`/创建标志支持 `O_NONBLOCK`/`O_CLOEXEC`，`fcntl` 实现 `F_DUPFD`/`F_DUPFD_CLOEXEC`/`F_GETFD`/`F_SETFD`/`F_GETFL`/`F_SETFL`，`dup3`/`pipe2` 支持 `O_CLOEXEC`，`socket`/`socketpair` 支持 `SOCK_CLOEXEC`/`SOCK_NONBLOCK`；`execve` 调用 `take_cloexec()` 关闭 `FD_CLOEXEC` 槽。`unlinkat` 使用 `Vfs::unlink` 移交的数据/元数据快照并调用 `detach_path`，使 live 描述共享脱链快照（`nlink` 饱和减 1，保留 `source_path` 用于 `fstat`/`ioctl` 设备识别；脱链目录 `path()` 为 `None`，不能再作为目录 fd/getdents 使用）；`O_TMPFILE` 创建后立即删除路径并通过同一脱链快照机制返回匿名文件；`renameat` 调用 `rename_path` 更新路径与子路径描述。net socket 槽为 `FileObject::Socket(token)`，socketpair 以 VFS 管道队列 `SocketPair { read_id, write_id, flags }` 实现并共享原子状态标志；`FileObject::Socket` 只匹配 `has_writer`，不匹配 `has_reader`。`FileDescription`/`FdStat`/`FileMeta` 携带 `atime`/`mtime`/`ctime`，`Vfs::set_times`/`FileDescription::set_times` 支持 `utimensat`；`FileDescription::flags` 的 `F_SETFL` 保留低两位访问位并将 `arg & !0x3` 写入状态位；`lseek` 对目录返回当前偏移；脱链文件读写/截断仅修改保留内存数据，不写回 VFS。
- `pselect6`/`ppoll` 由 `fs::api` 处理并经 `fs::fd::{select_ready, poll_revents}` 判定：管道/socketpair 使用 `pipe_poll` 与端点存活，net socket 通过 `net::api::socket_select_ready` 使用 `socket_readable`/`socket_writable`，普通文件/stdin/stdout/stderr 及其他 `Other` fd 为请求即就绪。`ppoll` 的 `POLLIN/POLLOUT/POLLERR/POLLHUP/POLLNVAL` 语义由 `poll_revents` 定义（net socket 仅返回 `POLLIN`/`POLLOUT`）；`select_ready` 对缺失 fd 不算就绪，`pselect6` 不置 fd 错误位且 `exceptfds` 仅清零写回；两者均忽略 `sigmask`，不处理真实文件状态、信号掩码或 syscall 自动重启（阻塞被信号打断返回 `EINTR`）。`ppoll` 使用 `WaitingPoll` + `poll_active`/`poll_deadline_ms`；`pselect6` 使用 `process::block_retry_until` 的 `WaitingFutex + net::WAKE_ID` 重试并共享 `poll_active`/`poll_deadline_ms`；`NetState.select_deadlines`/`wait_args` 仅保留结构字段与初始化，当前无读写路径。
- 信号已实现：`rt_sigaction`/`rt_sigprocmask`/`rt_sigsuspend`/`rt_sigreturn`/`rt_sigtimedwait`、`getitimer`/`setitimer`（仅 `ITIMER_REAL`）及 `kill`/`tkill`/`tgkill`；每进程 `[SigAction; 65]`、`sig_mask`、`sig_pending` 位图、`altstack`、`alarm_*`、`sigwait_*`、`rlimits` 与 `robust_list` 字段；`rt_sigaction` 在线程组内广播处置，`kill`/`tkill`/`tgkill` 记录 `si_code`（`SI_USER=0`/`SI_TKILL=-6`）与发送方 `tgid` 作为 `si_pid`，`SIGKILL`/致命信号终止整个线程组；线程退出按 robust list 标记 `FUTEX_OWNER_DIED` 并唤醒 `FUTEX_WAITERS`；`rt_sigtimedwait` 支持即时匹配、等待 `WaitingSignal`、超时 `EAGAIN` 与 `siginfo_t` 写回；`prlimit64` 维护 16 项 rlimit，默认 `RLIMIT_STACK(3)=(8 MiB, ∞)`、`RLIMIT_NOFILE(7)=(1024,1024)`，后者约束 fd 分配。信号投递经 HAL `encode_rt_sigframe`/`decode_rt_sigframe`（`siginfo_t` 含 `si_code` 与 `si_pid`），`load_elf` 为每个新地址空间映射 `SIGRETURN_TRAMPOLINE_VA` 页（`SIGRETURN_TRAMPOLINE_BYTES`，R+X）。`SIGCHLD` 在父进程显式设置非默认/非忽略处理器或等待时通知；`SIGSEGV` 由用户页故障路径投递；`SIGALRM` 由 `ITIMER_REAL` 到期置 pending；`rt_sigreturn` 解码失败退出码 139。限制：无信号排队（单 pending 位/信号）、无 `sigaltstack` 系统调用、无 `SA_RESTART`（阻塞路径被信号打断返回 `EINTR`）、无作业停止/继续状态（`SIGSTOP` 默认按终止处理）、`fatal` 集合 `{4,7,8,11}` 绕过忽略分支（显式 `SIG_IGN` 仍进入信号帧路径）、`restorer` 字段仅保存/回传、`execve` 保留 `sig_mask`/rlimits 且不清 `alarm_*`。`execve` 使用传入 `envp`（为空时默认 `PATH=/sbin:/usr/sbin:/bin:/usr/bin`），清空处置表/pending/altstack/robust_list/sigwait/poll 并按 `FD_CLOEXEC` 关闭 fd。
- 定时器已接入：`start_init` 启用 supervisor timer；`rearm_timer` 在 alarm/sleep/futex/poll/sigwait 截止时间与信号投递 tick（仅当前可运行进程有可投递 pending 信号时取 5 ms）中选择最近值调用 `set_next_timer_after_us`，两者都不存在时不读取时钟；`expire_timers_locked` 通过局部 `LazyClock` 在实际存在定时器时读取一次时间；`handle_timer_interrupt` 确认中断、处理 `ITIMER_REAL`/睡眠/futex/poll/sigwait 超时、投递 pending 信号并切换用户态进程；`trap.rs` 首先处理 `is_timer_interrupt()`。调度器仍可由 `finish_syscall` 在无就绪任务时用 `busy_wait_ms` 等待最近截止时间；无 SMP/内核抢占，无 `ITIMER_VIRTUAL`/`ITIMER_PROF`。
- 网络为纯内存 loopback IPv4/IPv6 TCP/UDP 实现（每 socket `VecDeque` 队列），`driver::probe_net` 仅完成 virtio-net 设备探测、特性协商与队列配置，不接入 `kernel::net` 栈；无真实网卡收发。`net::wake_net()` 经 `wake_net_waiters()` 在一次任务表锁内唤醒 `WaitingFutex(WAKE_ID)` 与 `WaitingPoll` 任务；管道/关闭/网络事件通过 `CloseEvents::wake`/`notify_pipe_event` 唤醒等待者。
- 无凭据模型：`getuid/geteuid/getgid/getegid` 恒返回 0，`set*uid/set*gid` 返回 0 且不保存状态；无权限检查；无进程组/会话/作业控制状态（`setsid` 由 `task::api` 返回当前 pid，`getrusage` 仅写全零 144 字节）；无 `fork` 专用编号（统一 `clone`）；`exit_group` 不终止同线程组其他线程（致命信号/`SIGKILL` 的强制终止才遍历线程组）。`mlock`/`munlock`/`munlockall` 恒成功，`mlockall`/`mlock2` 仅校验 flags；`mmap` 单次非保留分配受 `MAX_SINGLE_ALLOC_BYTES`（固定 20 MiB）与 `USER_VA_LIMIT` 约束并跳过内核 identity VA；`brk` 失败回滚已映射前缀；退出/被杀任务的旧空间延迟到下一次任务切换后释放。`fs::api` 的 `readlinkat` 对缺失路径返回 `ENOENT`、对现有路径返回 `EINVAL`，`msync` 返回 `0`，`mount`/`umount2` 仅校验目标为目录。

> 本文档对应当前源码；接口变更时应同步本目录中的签名与语义。
