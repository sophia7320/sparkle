# 调度、timer 抢占与退出释放

[架构总览](../README.md) / [任务子系统](README.md) / 调度

## `TaskManager`

`kernel/src/task/process.rs` 中的 `TaskManager` 是全局任务表与调度状态：

- `procs: BTreeMap<usize, Box<Process>>`。
- `queue: BinaryHeap<SchedEntry>`。
- `current`、`next_pid`、`next_seq`。
- 私有 `deferred_space`：暂存退出/被杀任务的旧 `SharedSpace`，下一次任务切换后在锁外释放。
- 通过 `spin::Lazy<Mutex<Option<TaskManager>>>` 惰性初始化；`start_init()` 加载 `/init` 后建立 PID 1。

任务查找：

- `find_proc` / `find_proc_mut` 直接使用 `BTreeMap::get` / `get_mut`，O(log n)。
- 两个函数保持 `#[inline(never)]`：LoongArch 释放构建内联后曾出现 `Option<&Process>` 查找错误，保持不内联以确保两架构行为一致。

## 调度点

任务切换发生在以下路径：

- 系统调用返回（`finish_syscall`）。
- 显式 `resched`：`sched_yield`、管道写等。
- 阻塞等待（`Sleeping`、`WaitingChild`、`WaitingPipe`、`WaitingFutex`、`WaitingPoll`、`WaitingSignal`）。
- 退出、`clone` 标记重调度、信号投递后的恢复点。
- supervisor timer 中断抢占用户态任务。

调度策略：

- `SchedEntry` 按 `priority` 降序、再按入队序号 FIFO、同序号按 pid 出队。
- 从 futex 唤醒的进程获得 4 次系统调用的 `wake_grace`；期间自动公平重调度延后，避免唤醒任务立即被抢占。
- `finish_syscall` 对 `resched` 总是入队并切换；对控制台写批量输出通过 `suppress_resched` 抑制单次切换；其余情况在无其他就绪任务且无唤醒时留在当前任务。
- 唤醒/切换逻辑与 `CloseEvents::wake`、`wake_net` 的调用在释放 `TASK_MANAGER` 后进行。

## supervisor timer 与用户态抢占

`start_init` 启用 supervisor timer 中断（平台一次性 timer）；`rearm_timer()` 计算下一次中断时间：

1. `earliest_deadline_us` 取所有非 `Zombie` 进程中以下截止时间的最小值：`ITIMER_REAL`、`Sleeping`、`WaitingFutex`、`WaitingPoll`、`WaitingSignal`。
2. 若当前 `Runnable` 进程存在可投递 pending 信号（`sig_pending & !sig_mask != 0` 或 `SIGKILL` pending），额外装入 5 ms 调度片 tick。
3. 取调度片 tick 与最近截止时间中的较小值写入 HAL timer；两者都不存在时不读取当前时间，直接按需确认定时器并清零 `TIMER_ARMED_DEADLINE`。仅在从未装载、新截止更早或已装载截止已过期时调用 `set_next_timer_after_us` 重新编程。

`expire_timers_locked(state)`：

- 遍历 `state.procs` 的非 `Zombie` 进程；仅在实际检查 alarm/sleep/futex/poll/sigwait 截止时间时通过局部 `LazyClock` 读取一次 HAL 时钟（同次遍历复用微秒与毫秒值），无定时器时不读取时钟。
- 仅在进程由非 `Runnable` 转为 `Runnable` 时记录 pid，遍历结束后统一入队，不分配全量 pid 列表。

`handle_timer_interrupt`：

- 确认定时器中断并清零 `TIMER_ARMED_DEADLINE`。
- 调用 `expire_timers_locked(state)`，使到期 alarm/sleep/futex/poll/sigwait 超时生效并投递/打断 pending 信号。
- 若当前进程为 `Runnable`：保存 `TrapFrame`、重新入队并切换到下一个就绪任务。
- 否则唤醒到期任务。
- 无就绪任务但有截止时间时，以 `ostd::hal::busy_wait_ms` 等到最近截止时间；无任务且无截止时间则调度器调用 `hal::exit(0)`。

约束：

- 内核态不可抢占；timer 中断只抢占用户态任务。
- 等待期间不持有任何全局锁；`rearm_timer` 在释放 `TASK_MANAGER` 后调用 HAL 的 `set_next_timer_after_us` 与 `acknowledge_timer_interrupt`。

## 退出空间延迟释放

- 退出/被杀进程的 `SharedSpace` 首先放入 `deferred_space`。
- 下一次任务切换释放任务锁后，交换并丢弃旧的 `SharedSpace`；`SharedSpaceInner::drop` 清理匹配的 `ACTIVE_ROOT`。
- 该设计避免在持有 `TASK_MANAGER` 时释放页表、触发页表页/内容页帧锁或其他重清理路径。

## 锁与调用边界

- `TaskManager` 锁内不调用 `CloseEvents::wake`；退出、信号强制终止等路径先生成关闭事件，释放任务锁后再唤醒管道/网络等待者。
- `wake_net_waiters()` 在单次 `TASK_MANAGER` 锁内依次唤醒 `WaitingFutex + WAKE_ID` 与全部 `WaitingPoll` 任务并入队；`wake_pipe_writers_inner` 在单次任务锁内查找并唤醒等待写者，`wake_pipe_readers_inner` 先收集等待者再在锁外读取管道与拷贝用户内存。
- `TASK_MANAGER -> FdTable.slots`；`NET -> TASK_MANAGER -> FdTable.slots`。
- `FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER` 仅出现在 `ProcFs` 读取任务表路径；其余子系统进入 VFS/网络前先释放任务锁。
- `TASK_MANAGER` 相关函数在进入 VFS/网络处理前释放任务锁：`execve_current` 读 VFS、`mmap_current` 释放任务锁后调用 `desc.mmap_data()`、`getdents64` 仅在 `SharedSpace::with_user_write` 时保持任务锁。

## 相关接口

- [kernel/task/process.md](../../interface/kernel/task/process.md)
- [ostd/hal/mod.md](../../interface/ostd/hal/mod.md)（timer 编程）
- [内存地址空间](../memory/address_space.md)（`ACTIVE_ROOT`）
- [信号与等待](signals.md)
