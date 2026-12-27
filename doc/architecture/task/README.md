# 任务子系统

[架构总览](../README.md) / 任务子系统

## 组成

| 模块 | 职责 | 详细文档 |
| --- | --- | --- |
| `kernel/src/task/process.rs` | `TaskManager`、`Process`、`SharedSpace`、调度、信号、定时器、rlimit、SysV 共享内存、退出释放 | [scheduling.md](scheduling.md)、[signals.md](signals.md)、[vm.md](../memory/vm.md) |
| `kernel/src/task/elf.rs` | ELF64 加载、用户栈、`argv/envp/auxv`、`rt_sigreturn` trampoline 页 | [lifecycle.md](lifecycle.md) |
| `kernel/src/task/init.rs` | 启动 `/init`、创建 PID 1、进入用户态 | [lifecycle.md](lifecycle.md)、[boot.md](../boot.md) |
| `kernel/src/task/api.rs` | 任务、信号、定时器、`prlimit64`、`setsid`、`getrusage` 等系统调用 | [syscalls.md](../syscalls.md) |
| `kernel/src/trap.rs` | timer、页故障、系统调用与信号投递策略 | [boot.md](../boot.md)、[signals.md](signals.md) |

## 核心对象

### `Process`

`Process` 位于 `TaskManager` 的 `BTreeMap<usize, Box<Process>>` 中，记录：

- 身份：`pid`、`tgid`、`ppid`、`comm`、`exe_path`、`cwd`。
- 状态：运行状态（含 `WaitingSignal`）、退出码、`space: Option<SharedSpace>`、保存的 `TrapFrame`。
- 文件与等待：`fds: FdTable`、等待子进程信息、管道等待信息、睡眠/futex/poll/sigwait 截止时间。
- 信号：`sig_actions: [SigAction; 65]`、`sig_mask`/`sig_pending`（64 位位图，对应信号 1..64）、`sig_codes`/`sig_pids`、`altstack`。
- 定时与退出：`alarm_next_us`/`alarm_interval_us`、`clear_child_tid`、`robust_list`、`rlimits: [(u64,u64);16]`。
- 调度策略：`priority`、`resched`、`suppress_resched`、`wake_grace`、`jump_to_user` 等。

虚存状态 `brk_start`/`brk`、`mmap_next`、`LazyVma` 与驻留页集合由 `SharedSpace` 内的 `MmState` 管理。

### `SharedSpace`

`SharedSpace(Arc<SharedSpaceInner>)`：

- 持有 `Mutex<AddressSpace>` 与 `Mutex<MmState>`，支持 `CLONE_VM` 在线程间共享同一地址空间与映射状态。
- `fork` 为子进程创建独立页表与克隆的 `MmState`（COW 地址空间）；`execve` 替换为新地址空间与 `MmState`。
- `SharedSpaceInner` 缓存根物理地址并跟踪 `ACTIVE_ROOT`；地址空间激活缓存见 [memory/address_space.md](../memory/address_space.md)。
- 退出/被杀任务的旧 `SharedSpace` 放入 `TaskManager.deferred_space`，在任务锁外释放。

### `FdTable`

- `FdTable` 以 `Arc<Mutex<Vec<Option<FdSlot>>>>` 保存 fd 槽位与每槽 `FD_CLOEXEC`（硬上限 `MAX_FDS = 1024`，实际受 `RLIMIT_NOFILE` 约束）。
- `fork` 克隆槽位并共享底层 `FileDescription`；`CLONE_FILES` 共享同一张表。
- fd 对象、关闭事件与描述锁见 [fs/fd.md](../fs/fd.md)。

## 状态与调度入口

进程状态包括 `Runnable`、`WaitingChild`、`WaitingPipe`、`Sleeping`、`WaitingFutex`、`WaitingPoll`、`WaitingSignal`、`Zombie`。调度与 timer 抢占见 [scheduling.md](scheduling.md)；阻塞等待与超时细节见 [signals.md](signals.md) 与 [io.md](io.md)。

## 锁与协作边界

| 锁 | 范围 | 主要约束 |
| --- | --- | --- |
| `TASK_MANAGER` | 全局任务表、队列、当前任务 | 持有期间不执行重清理；旧 `SharedSpace`/`CloseEvents::wake` 在锁外释放或调用 |
| `FdTable.slots` | 每进程 fd 槽位 | `TASK_MANAGER -> FdTable.slots` |
| `FileDescription.inner` | 单打开描述 | 可调用 `with_vfs`；与 `DetachedFile` 形成 `inner -> DetachedFile` |
| `SharedSpaceInner.mm` / `space` | 每地址空间 | 固定 `mm -> space` |
| `VFS`/`RootFs` 组件锁 | 文件系统 | `FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER`（`ProcFs` 路径） |
| `NET` | loopback socket 状态 | `NET -> TASK_MANAGER -> FdTable.slots` |

完整跨子系统锁顺序见 [内核接口索引](../../interface/kernel/README.md)。`CloseEvents::wake` 必须在释放 `TASK_MANAGER` 后调用；`TASK_MANAGER` 相关函数进入 VFS/网络处理前先释放任务锁。

## 相关接口

- [kernel/task/mod.md](../../interface/kernel/task/mod.md)
- [kernel/task/process.md](../../interface/kernel/task/process.md)
- [kernel/task/elf.md](../../interface/kernel/task/elf.md)
- [kernel/task/init.md](../../interface/kernel/task/init.md)
- [kernel/task/api.md](../../interface/kernel/task/api.md)
- [内核锁顺序](../../interface/kernel/README.md)
