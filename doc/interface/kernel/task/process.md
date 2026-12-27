# `kernel::task::process`

源文件：`task/process.rs`（`pub(crate) mod process`；本文中 `pub` 项在 `sparkle_kernel` crate 内可见，不属于库的外部公开 API）。模块是内核调度、进程/线程、共享地址空间、等待/唤醒与内存映射系统调用的实现核心。

## 全局状态与常量

私有常量：`MMAP_BASE: UserAddr = 0x0000_0000_4000_0000`、`MAP_FIXED: usize = 0x10`、`MAP_ANONYMOUS: usize = 0x20`、`MAX_FDS: usize = 1024`。
私有全局：`static TASK_MANAGER: spin::Lazy<Mutex<Option<TaskManager>>>`。

- 私有 clone 标志（crate 内常量）：`const CLONE_VM: usize = 0x100`、`const CLONE_THREAD: usize = 0x1_0000`、`const CLONE_SETTLS: usize = 0x8_0000`、`const CLONE_PARENT_SETTID: usize = 0x10_0000`、`const CLONE_CHILD_CLEARTID: usize = 0x20_0000`、`const CLONE_CHILD_SETTID: usize = 0x100_0000`，以及内部标志：

```rust
pub const CLONE_REPLACE: usize = 1 << 63; // 让 clone 路径执行 execve 替换当前镜像
```

## `SharedSpace` 与地址空间管理

### 私有类型

```rust
#[derive(Clone)]
struct LazyVma { end: usize, perm: UserPerm } // 起始地址作为 BTreeMap 键

#[derive(Clone)]
struct MmState {
    brk_start: UserAddr,
    brk: UserAddr,
    mmap_next: UserAddr,
    vmas: BTreeMap<usize, LazyVma>, // 已登记匿名延迟映射范围（按起始地址）
    resident: BTreeSet<usize>,      // 已通过 map_lazy_page 物化的页起始地址
}

struct SharedSpaceInner {
    space: Mutex<AddressSpace>, // ostd 用户地址空间
    mm: Mutex<MmState>,         // 内核侧 mmap/brk 元数据
}
```

`MmState` 私有方法：`new(brk_start)`（`brk=brk_start`、`mmap_next=MMAP_BASE`、vmas/resident 空）、`vma_perm(page) -> Option<UserPerm>`（取覆盖 page 的最近 VMA 权限）、`remove_vmas_range(start,end)`（删除/裁剪相交 VMA，保留范围外左右片段）、`set_vma_perms(start,end,perm)`（按区间切分并为覆盖部分设置权限）、`overlaps(start,end) -> bool`、`map_lazy_page(space,page,need) -> bool`、`map_lazy_range(space,addr,len,need) -> bool`、`unmap_range(space,start,end)`、`mprotect_range(space,start,end,perm) -> bool`。私有自由函数 `gaps_in(vmas,start,end) -> Vec<(usize,usize)>` 计算 `[start,end)` 内未被任何 VMA 覆盖的区间；`align_up_page(UserAddr) -> Option<UserAddr>`。

`map_lazy_page`：页已 resident → `false`；无覆盖 VMA → `false`；VMA 权限为空 → `false`；`need=Some(perm)` 时：`need == READ` 允许 `VMA` 有 `READ` 或 `WRITE`，其他 need 要求 VMA 权限包含 need，不满足返回 `false`；调用 `space.map_user_page(UserAddr(page), perm)`（失败 `false`），成功后插入 `resident` 并返回 `true`。
`map_lazy_range`：`len==0` 为 `true`；`end = start.checked_add(len)` 溢出 `false`；逐页（从 `start` 向下页对齐到 `end`）：未 resident 且存在 VMA 时调用 `map_lazy_page(page, Some(need))`，任一失败返回 `false`。注意覆盖 `PROT_NONE`（空权限）VMA 的范围会因 `map_lazy_page` 失败而使访问闭包失败。
`unmap_range`：先对 `resident` 中位于 `[start,end)` 的页调用 `space.unmap_user_page` 并从 resident 移除；再对 `gaps_in(vmas,start,end)` 中每个 gap 的每页调用 `space.unmap_user_page`；最后 `remove_vmas_range`。
`mprotect_range`：计算 gaps；`set_vma_perms(start,end,perm)`；对 resident 页 `set_user_page_perm(perm)`，失败返回 `false`；对 gap 区间每页（按页）`set_user_page_perm(perm)`，失败返回 `false`；成功 `true`。

### `SharedSpace`

```rust
/// 进程/线程共享的地址空间句柄；`Arc` 克隆共享同一 `space` 与 `mm`。
pub struct SharedSpace(Arc<SharedSpaceInner>);

impl SharedSpace {
    pub fn new(space: AddressSpace, brk_start: UserAddr) -> Self;
    pub fn share(&self) -> Self; // Arc::clone
    pub fn fork(&self) -> Option<Self>;
    pub fn activate(&self);
    pub fn root_phys_addr(&self) -> PhysAddr;
    pub fn read_user(&self, addr: UserAddr, data: &mut [u8]) -> bool;
    pub fn write_user(&self, addr: UserAddr, data: &[u8]) -> bool;
    pub fn with_user_read<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&[&[u8]]) -> R,
    ) -> Option<R>;
    pub fn with_user_write<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R>;
    pub fn handle_fault(&self, va: UserAddr) -> bool;
    pub fn handle_lazy_fault(&self, va: UserAddr) -> bool;
}
```

- `new`：将 `AddressSpace` 与 `MmState::new(brk_start)` 放入 `Arc<SharedSpaceInner>`。
- `fork`：先锁 `mm` 再锁 `space`，调用 `space.fork()`（COW 子地址空间；失败 `None`），克隆 `MmState`，返回新的 `SharedSpace`（子任务独立页表与 mmap/brk 状态，底层帧 COW 共享）。
- `activate`：锁 `space` 调用 `AddressSpace::activate()`（切换当前硬件根页表并刷新 TLB）。
- `root_phys_addr`：锁 `space` 返回 `root_phys_addr()`。
- `with_user_read`：加锁顺序 `mm` → `space`；`mm.map_lazy_range(&mut space, addr, len, UserPerm::READ)` 失败返回 `None`；随后 `drop(mm)`，在仍持有 `space` 互斥锁时调用 `space.with_user_read(addr,len,f)`；`space.with_user_read` 的页帧锁在闭包期间持有，闭包不得阻塞/重入/获取其他全局锁。
- `with_user_write`：同上但 need `UserPerm::WRITE`，调用 `space.with_user_write(addr,len,f)`，闭包接收 `&mut [&mut [u8]]`。
- `read_user`：基于 `with_user_read`，以逐字节迭代器 `flat_map`/`zip` 填充 `data`，闭包返回所有目标字节恰好填满；整体 `unwrap_or(false)`。
- `write_user`：基于 `with_user_write`，逐字节 `zip` 写入 `data`，闭包返回所有源字节恰好消费；`unwrap_or(false)`。
- `handle_fault`：锁 `mm` 与 `space`；先 `space.resolve_cow(va)`，成功返回 `true`；否则 `page = va & !(PAGE_SIZE-1)`，`mm.map_lazy_page(&mut space, page, None)`（对匿名延迟 VMA 任意非空权限页物化，不再检查访问类型；实际读写权限由调用路径/故障来源保证）。
- `handle_lazy_fault`：锁 `mm` 与 `space`；只对页对齐地址调用 `mm.map_lazy_page(..., None)`，不先尝试 COW。
- 私有内存系统调用实现：
  - `brk(&self, addr: UserAddr) -> Result<UserAddr, Errno>`：`addr==0` 返回当前 `mm.brk`；`addr < mm.brk_start` 返回当前 `mm.brk`（钳制）；`addr > mm.brk` 时从 `align_up_page(mm.brk)` 到 `align_up_page(addr)` 逐页 `map_user_page(READ|WRITE)`，映射失败返回 `Ok(mm.brk)`（保留旧 brk；已映射的前缀页不回滚）；最后 `mm.brk = addr` 返回 `Ok(addr)`。缩小 brk 只更新 `mm.brk`，不解除映射。
  - `mmap(&self, addr, len, prot, flags, file_data: Option<&[u8]>, offset) -> SyscallResult`：要求 `len != 0`、`addr.is_aligned_4k()`、`offset % PAGE_SIZE == 0`，否则 `EINVAL`；`page_count=len.div_ceil(PAGE_SIZE)`、`total=page_count*PAGE_SIZE`（`ENOMEM` 溢出）；`perm = UserPerm::from_bits_truncate(prot as u8)`。目标地址：`addr==0` 时从 `align_up_page(mm.mmap_next)` 取，`checked_add(total)` 失败 `ENOMEM`；`addr!=0` 且非 `MAP_FIXED` 时若与现有 VMA 重叠则回退到 `mmap_next` 对齐地址（溢出 `ENOMEM`），否则使用 `addr`；`end=target+total`（溢出 `ENOMEM`）。若 `flags & MAP_FIXED != 0`：先 `mm.unmap_range(&mut space,target,end)`。若 `file_data=Some(data)`：对 target..end 每页 `map_user_page(perm|WRITE)`（失败 `ENOMEM`）；若 `offset<data.len()`，拷贝 `min(data.len()-offset,total)` 字节到用户 `target`（`write_user` 失败 `EFAULT`）；随后每页 `set_user_page_perm(perm)`（失败 `EFAULT`）；不登记 VMA（文件映射立即驻留）。否则（匿名）：在 `mm.vmas` 插入 `LazyVma{end,perm}`（`mmap_next` 之后访问时才分配物理页）。最后 `mm.mmap_next = max(mm.mmap_next, end)`，返回 `target` 地址。注意匿名映射不校验 `prot` 全零；后续访问被 `map_lazy_page` 拒绝；`MAP_FIXED` 会先清除目标范围旧映射（resident + gaps）再安装。
  - `munmap(&self, addr, len) -> SyscallResult`：要求 `addr.is_aligned_4k()` 且 `len != 0` 否则 `EINVAL`；`total` 向上页对齐（溢出 `EINVAL`）；`end=addr+total`（溢出 `EINVAL`）；锁 `mm`/`space` 调 `mm.unmap_range(&mut space, addr,end)`；`Ok(0)`。不要求范围内存在映射。
  - `mprotect(&self, addr, len, perm) -> SyscallResult`：要求 `addr.is_aligned_4k()` 否则 `EINVAL`；`len==0` 返回 `Ok(0)`；向上页对齐并将 `end` checked（溢出 `EINVAL`）；锁 `mm`/`space` 调 `mm.mprotect_range`，失败 `Err(EFAULT)`；`Ok(0)`。

## 文件描述符与进程状态

```rust
#[derive(Clone)]
pub enum FdKind {
    Stdin,
    Stdout,
    Stderr,
    File { path: String, offset: usize, readable: bool, writable: bool },
    Dir { path: String, offset: usize },
    PipeRead(usize),
    PipeWrite(usize),
    Socket { read_id: usize, write_id: usize },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Runnable,
    WaitingChild,
    WaitingPipe,
    Sleeping,
    WaitingFutex,
    Zombie,
}

pub struct PipeWait {
    pub id: usize,
    pub addr: UserAddr,
    pub len: usize,
    pub write: bool,
}

pub struct Process {
    pub pid: usize,
    pub tgid: usize,
    pub ppid: usize,
    pub state: ProcState,
    pub exit_code: i32,
    pub space: Option<SharedSpace>,
    pub ctx: Option<TrapFrame>,
    pub cwd: String,
    pub comm: String,
    pub exe_path: String,
    pub fds: Vec<Option<FdKind>>,
    pub wait_pid: i32,
    pub wait_addr: UserAddr,
    pub pending_pipe: Option<PipeWait>,
    pub sleep_until_ms: u64,
    pub futex_addr: usize,
    pub futex_deadline_ms: u64,
    pub clear_child_tid: UserAddr,
    pub resched: bool,
    pub jump_to_user: bool,
    pub priority: i32,
    pub in_queue: bool,
}
```

- `FdKind` 的 `File` 以路径字符串标识文件（非 inode 句柄），`readable`/`writable` 由 `openat` 访问模式决定；`Socket` 在 `fs::api` 用作 socketpair 管道读写端（`read_id`/`write_id` 为 VFS 管道 id），在 `net::api` 用作网络 socket（`read_id=WAKE_ID`、`write_id` 为网络 token）。
- `ProcState`：`Runnable` 就绪；`WaitingChild` 等待子进程；`WaitingPipe` 阻塞于管道读/写；`Sleeping` 定时睡眠；`WaitingFutex` 阻塞于 futex（含网络阻塞重试，`futex_addr=WAKE_ID`）；`Zombie` 已退出待回收（非线程）；线程退出时直接移除不入僵尸表。
- `Process::new(pid, ppid, space, ctx, cwd)`（私有）：`tgid=pid`、`state=Runnable`、`exit_code=0`、`comm="init"`、`exe_path="/init"`、`fds=[Some(Stdin),Some(Stdout),Some(Stderr)]`、`wait_pid=0`、`wait_addr=default`、`pending_pipe=None`、`sleep_until_ms=0`、`futex_addr=0`、`futex_deadline_ms=0`、`clear_child_tid=default`、`resched=false`、`jump_to_user=false`、`priority=0`、`in_queue=false`。

`Process` 公开方法：

```rust
pub fn alloc_fd(&mut self, kind: FdKind) -> Result<usize, Errno>;
pub fn alloc_fd_from(&mut self, min: usize, kind: FdKind) -> Result<usize, Errno>;
pub fn get_fd(&self, fd: usize) -> Option<&FdKind>;
pub fn get_fd_mut(&mut self, fd: usize) -> Option<&mut FdKind>;
pub fn close_fd(&mut self, fd: usize) -> bool;
pub fn set_fd(&mut self, fd: usize, kind: FdKind) -> Result<(), Errno>;
```

- `alloc_fd`：优先填充 `fds` 中第一个 `None` 槽；无空槽时若 `fds.len() >= MAX_FDS`（1024）返回 `EMFILE`；`try_reserve(1)` 失败 `ENOMEM`；追加并返回新索引。
- `alloc_fd_from(min, kind)`：`min >= MAX_FDS` → `EMFILE`；在 `[min, fds.len())` 找第一个空槽；否则 `index = max(min, fds.len())`，若 `index >= MAX_FDS` → `EMFILE`；预留并 `resize(index+1, None)`；设置 `index`；返回索引。
- `get_fd`/`get_fd_mut`：越界或槽为空返回 `None`。
- `close_fd`：槽存在为 `Some` 时置 `None` 并返回 `true`，否则 `false`。
- `set_fd`：`fd >= MAX_FDS` → `EBADF`；必要时 `try_reserve` 后 `resize(fd+1, None)`（失败 `ENOMEM`）；写入 `Some(kind)`；返回 `Ok(())`。不检查目标槽是否已有 fd（直接覆盖）。

## 调度队列与任务管理器

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SchedEntry { /* 私有字段：priority: i32, seq: u64, pid: usize */ }

impl Ord for SchedEntry;
impl PartialOrd for SchedEntry;

pub struct TaskManager {
    pub procs: BTreeMap<usize, Box<Process>>,
    pub queue: BinaryHeap<SchedEntry>,
    pub current: usize,
    pub next_pid: usize, // 初始 2
    pub next_seq: u64,   // 初始 0
}

pub struct ProcInfo {
    pub pid: usize,
    pub ppid: usize,
    pub state: char, // 'R'/'S'/'Z'
    pub comm: String,
}
```

- `SchedEntry::cmp`：先按 `priority` 降序（高优先级先出堆），再按 `seq` 升序（早入队先出），再按 `pid` 升序（小 pid 先出）。无公开构造器；由 `TaskManager::enqueue` 创建。
- `TaskManager` 私有方法：
  - `wake_timers(&mut self, now: u64)`：遍历任务：`Sleeping` 且 `sleep_until_ms <= now` 置 `Runnable`、清 `sleep_until_ms=0`；`WaitingFutex` 且 `futex_deadline_ms != 0 && <= now` 置 `Runnable`、清 `futex_deadline_ms=0`，若有 `ctx` 则 `ctx.set_syscall_return(Errno::ETIMEDOUT.as_isize())`；对每个唤醒 pid 调 `enqueue`。
  - `enqueue(&mut self, pid)`：仅当进程存在、`state == Runnable` 且 `!in_queue` 时置 `in_queue=true`，以 `(priority, next_seq, pid)` 构造 `SchedEntry` 入 `queue`，`next_seq` 自增（wrapping）。
  - `dequeue_runnable(&mut self) -> Option<usize>`：循环弹出堆项；丢弃已删除 pid 的过期项；置 `proc.in_queue=false`；仅当 `proc.state == Runnable` 时返回 pid，否则继续。
- 调度不变量：进程处于 `queue` 中必有 `in_queue=true`；出队/清理时清 `in_queue`；唤醒/入队只通过 `enqueue`。

## 启动入口

```rust
pub fn start_init() -> !;
```

- 私有 `load_init() -> Option<(LoadedElf, UserAddr)>`：`with_vfs(|vfs| vfs.read_file("/init"))??` 读 `/init`；闭包 `read_file = |path| with_vfs(|vfs| vfs.read_file(path)).flatten()`；`elf::load_elf(&bytes, &mut read_file)?`；`elf::setup_user_stack(&mut loaded, &["/init"])?`。
- `start_init`：调用 `load_init()`，失败记录 `init: failed to load /init` 并 `crate::hal::exit(1)`；初始化 `TASK_MANAGER` 为 `Some(TaskManager{procs:空, queue:空, current:0, next_pid:2, next_seq:0})`；创建 PID 1：`Process::new(1, 0, SharedSpace::new(loaded.space, loaded.brk_start), None, "/")`；取 `space.activate()` 与 `root = space.root_phys_addr()`（缺失/缺失地址空间则记录错误并 `exit(1)`）；插入 `procs[1]`、`current=1`；调用 `ostd::task::enter_user_root_phys(root, loaded.entry, sp)` 进入用户态不返回。`loaded.entry` 为最终入口（含解释器时解释器入口）；初始 `ctx` 为 `None`（直接以硬件入口进入用户态）。

## trap/syscall 调度钩子

```rust
pub fn prepare_syscall(frame: &mut TrapFrame);
pub fn finish_syscall(frame: &mut TrapFrame, result: isize);
pub fn handle_page_fault(va: UserAddr) -> bool;
pub fn handle_lazy_page_fault(va: UserAddr) -> bool;
```

- `prepare_syscall(frame)`：锁 `TASK_MANAGER`；若已初始化且当前 pid 对应进程存在：若进程有 `space` 调用 `space.activate()`；`proc.ctx = Some(*frame)`（`TrapFrame` 为 `Copy`）。`frame` 的 `sepc` 已被 trap 入口 `advance_sepc(4)` 推进到 syscall 下一条指令。无任务管理器/当前进程时静默返回。
- `finish_syscall(frame, result)`：循环恢复/切换进程：
  1. 锁定 `TASK_MANAGER`；未初始化则解锁、`frame.set_syscall_return(result)` 并返回。
  2. 当前进度：
     - 若 `proc.jump_to_user` 为真：清标志，取 `proc.ctx` 赋给 `*frame`（`execve` 已写入新上下文），激活其 `space`，返回（不应用本次 `result` 到新镜像）；若 `ctx` 意外缺失保持 `frame` 不动（`if let Some(ctx)`）。
     - 若 `proc.state == Runnable`：`frame.set_syscall_return(result)`；`proc.ctx = Some(*frame)`；若 `proc.resched` 为真清标志并置 `need_resched=true, reschedule_current=true`。
     - 否则（非 Runnable 或当前进程缺失/任务表缺失）：`need_resched=true`。
  3. 若 `!need_resched` 返回；若 `reschedule_current` 调用 `state.enqueue(current)`；调用 `state.wake_timers(current_time_ms())`；`state.dequeue_runnable()` 选下一个 pid。
  4. 选中 `Some(pid)`：解锁后重新加锁获取 `procs[pid]` 与其 `ctx`（缺失则记录 `scheduler: ...` 并 `hal::exit(1)`）；`*frame = ctx`；激活其 `space`；返回（由 trap 入口恢复该进程）。
  5. 选中 `None`：计算所有睡眠/带 deadline 的 futex 任务中最早截止时间（`Sleeping` 的 `sleep_until_ms`、`WaitingFutex` 且 `futex_deadline_ms != 0` 的截止值）的最小值：
     - 若存在 `earliest`：`wait_ms = deadline.saturating_sub(now).max(1)`；释放 `TASK_MANAGER` 锁；`ostd::hal::busy_wait_ms(wait_ms)`；重新加锁，重新扫描 `Sleeping`/`WaitingFutex` 到期任务：置 `Runnable`、清零计时字段，futex 超时设置 `ctx` 返回 `ETIMEDOUT.as_isize()`，逐个 `enqueue`；`continue` 循环重新调度。
     - 若不存在 `earliest`（无就绪、无定时等待）：退出循环并调用 `crate::hal::exit(0)`。注意 `exit_current` 正常退出最后一个进程时 `finish_syscall` 会进入此路径关机。
- `handle_page_fault(va)`：获取当前进程 `SharedSpace`（`share()`），调用 `space.handle_fault(va)`；无当前进程返回 `false`。
- `handle_lazy_page_fault(va)`：同上，调用 `space.handle_lazy_fault(va)`。

## 进程查询与身份

```rust
pub fn with_current_process<R>(f: impl FnOnce(&mut Process) -> R) -> Option<R>;
pub fn current_pid() -> SyscallResult;
pub fn current_tid() -> SyscallResult;
pub fn set_tid_address(addr: UserAddr) -> SyscallResult;
pub fn current_ppid() -> SyscallResult;
pub fn current_pid_value() -> Option<usize>;
pub fn process_snapshot() -> Vec<ProcInfo>;
pub fn process_exists(pid: usize) -> bool;
```

- `with_current_process`：锁 `TASK_MANAGER`；若未初始化/无当前 pid 对应进程返回 `None`；否则调用 `f(&mut Process)` 返回 `Some(R)`。闭包内禁止阻塞或获取 `VFS`/`NET`（锁顺序 `TASK_MANAGER -> SharedSpace`；`VFS`/`NET` 必须先于 `TASK_MANAGER` 获取）。
- `current_pid`：当前进程 `tgid as isize`，无进程 `EINVAL`；`current_tid`：当前进程 `pid as isize`，无进程 `EINVAL`；`current_ppid`：`ppid as isize`，无进程 `EINVAL`。
- `set_tid_address(addr)`：锁任务表取当前进程，写 `clear_child_tid = addr`，返回 `Ok(proc.pid as isize)`；无任务/当前进程 `EINVAL`。
- `current_pid_value`：返回 `state.current`（任务表未初始化 `None`；注意即使 `procs` 无该 pid 仍返回 `current`）。
- `process_snapshot`：复制每个进程 `ProcInfo { pid, ppid, state, comm }`；状态字符：`Runnable → 'R'`，`WaitingChild | WaitingPipe | Sleeping | WaitingFutex → 'S'`，`Zombie → 'Z'`；按 `BTreeMap` pid 升序。
- `process_exists`：任务表含 pid（不区分 `Zombie`）。

## `clone`/`execve`

```rust
pub fn clone_current(
    flags: usize,
    new_sp: Option<UserAddr>,
    parent_tid: UserAddr,
    child_tid: UserAddr,
    tls: usize,
    path: Option<&str>,
    argv: &[String],
) -> SyscallResult;
```

- `flags & CLONE_REPLACE != 0`：要求 `path` 为 `Some` 否则 `EINVAL`，调用私有 `execve_current(path, argv)`（替换当前进程镜像）。
- 否则调用私有 `clone_process(flags, new_sp, parent_tid, child_tid, tls)`：
  - 锁 `TASK_MANAGER` 取 `state`（失败 `EINVAL`）；`child_pid = state.next_pid`；当前进程 `parent`、`parent_ctx = parent.ctx`、`parent_space = parent.space`（缺失 `EINVAL`）。
  - `child_space = if flags & CLONE_VM != 0 { parent_space.share() } else { parent_space.fork().ok_or(ENOMEM)? }`。
  - `child_ctx = parent_ctx.fork_child(new_sp)`（`a0` 清零；`new_sp` 为 `Some` 时替换子 `sp`）；若 `CLONE_SETTLS` 且 `tls` 设置则 `child_ctx.set_tls(tls)`。
  - `CLONE_PARENT_SETTID` 且 `parent_tid != 0`：向 `parent_space.write_user(parent_tid, &(child_pid as i32).to_le_bytes())`（错误忽略）。
  - `CLONE_CHILD_SETTID` 且 `child_tid != 0`：向 `child_space.write_user(child_tid, &(child_pid as i32).to_le_bytes())`（错误忽略）。
  - `state.next_pid += 1`；构造子 `Process`：`pid=child_pid`、`tgid= if CLONE_THREAD { parent.tgid } else { child_pid }`、`ppid=parent.pid`、`state=Runnable`、`space=Some(child_space)`、`ctx=Some(child_ctx)`、克隆 `cwd`/`comm`/`exe_path`/`fds`（`Vec<Option<FdKind>>` 深克隆 `FdKind` 值）、`wait_pid=0`、`wait_addr=default`、`pending_pipe=None`、`sleep_until_ms=0`、futex 字段 0、`clear_child_tid = if CLONE_CHILD_CLEARTID { child_tid } else { default }`、`resched=false`、`jump_to_user=false`、`priority=parent.priority`、`in_queue=false`。
  - 插入子进程到 `procs`；`enqueue(child_pid)`；置父 `resched=true`；返回 `Ok(child_pid as isize)`。
  - 注意：`CLONE_THREAD` 当前仅共享 `tgid` 与（配合 `CLONE_VM`）地址空间；fd 表按值克隆而非共享，未实现 `CLONE_FILES`/`CLONE_FS`/`CLONE_SIGHAND`/线程组退出等语义；`CLONE_PARENT_SETTID`/`CLONE_CHILD_SETTID` 写入失败被忽略；子进程初始 `exit_code=0`、`comm` 继承父 `comm`。
- 私有 `execve_current(path, argv) -> SyscallResult`：
  1. 当前 `cwd`（无当前进程回退 `"/"`）；`canonical = normalize(&cwd, path)`；`load_path = resolve_exec_path(&canonical)`：私有 `resolve_exec_path` 对 `"/proc/self/exe"` 返回当前进程 `exe_path`，否则返回原路径；用于 BusyBox ash 在 `execve` 返回 `ENOEXEC` 时重执行 `/proc/self/exe`。
  2. `args: Vec<String> = argv.to_vec()`；`bytes = with_vfs(|vfs| vfs.read_file(&load_path)).flatten().ok_or(ENOENT)?`。
  3. Shebang 解析循环（`while bytes.starts_with(b"#!")`）：`depth >= 4` → `EINVAL`；取行到首个 `\n` 或 `\r`；`core::str::from_utf8(&bytes[2..line_end])` 失败 `EINVAL`；trim；按首个空白拆为 `interpreter` 与 `optional_arg`（非空才保留）；解释器为空 `EINVAL`；`interpreter_path = normalize("/", interpreter)`；构造新 `args`：`[interpreter_path, optional_arg?, load_path, args[1..]]`（若原 `args.len()>1` 追加除 argv[0] 外其余）；`load_path = resolve_exec_path(&interpreter_path)`；重新读文件（失败 `ENOENT`）。
  4. `load_elf(&bytes, &mut read_file)`（`read_file` 闭包经 `with_vfs` 读取任意路径）：`Some(loaded)` 继续；`None` 且 `is_elf(&bytes)` 为真返回 `EINVAL`；`None` 且非 ELF 返回 `ENOEXEC`。
  5. `fallback = load_path.rsplit('/').next().unwrap_or(&load_path)`；若 `args` 为空则 `setup_user_stack(&mut loaded, &[fallback])`，否则以 `args.iter().map(String::as_str).collect()` 作为 argv；失败 `ENOMEM`。
  6. 锁定 `TASK_MANAGER`：取当前进程 `proc` 与旧 `ctx = proc.ctx.ok_or(EINVAL)?`；构造新 `ctx = old_ctx; ctx.reset_user(loaded.entry, sp)`（清通用寄存器、设 PC/SP、清除用户 trap 状态位）；将 `proc.space` 替换为 `Some(SharedSpace::new(loaded.space, loaded.brk_start))`（旧 `space` 移出后在新空间激活后释放）；激活新空间；`proc.ctx = Some(ctx)`；`proc.jump_to_user = true`；`proc.exe_path = load_path.clone()`；`proc.comm` 取 `args.first().cloned().unwrap_or_else(|| load_path.clone())` 的最后 `/` 段（无则 `"process"`）；返回 `Ok(0)`。失败发生在锁之前时旧进程地址空间不被修改；进程保留原 fd 表、cwd 等字段，仅替换镜像与地址空间。

## 进程退出、等待与信号占位

```rust
pub fn wait4_current(pid: i32, status_addr: UserAddr, options: i32) -> SyscallResult;
pub fn exit_current(code: i32) -> SyscallResult;
pub fn kill_pid(pid: i32, sig: i32) -> SyscallResult;
```

- `wait4_current`：锁 `TASK_MANAGER`（未初始化 `ECHILD`）；遍历 `procs` 查找 `ppid == current && (pid == -1 || pid == index as i32)` 的子进程，记录 `has_child` 与首个 `Zombie`。
  - 找到僵尸子进程：取 `exit_code`，构造 `wait_status(code)` = `((code & 0xff) as u32) << 8` 的 4 字节 LE；若 `status_addr != 0`，取当前进程 `space`（缺失 `EFAULT`）调用 `write_user(status_addr, &status)`，失败 `EFAULT`；从 `procs` 移除子进程；返回 `Ok(child_pid as isize)`。
  - 无子进程：`ECHILD`。
  - 有子进程但无僵尸且 `options & 1 != 0`（`WNOHANG`）：`Ok(0)` 不阻塞。
  - 否则置当前进程 `state=WaitingChild`、`wait_pid=pid`、`wait_addr=status_addr`，返回 `Ok(0)`（随后 `finish_syscall` 因非 Runnable 切换走）。
  - `pid == 0` 按当前条件不匹配任何子进程，返回 `ECHILD`。
- `exit_current(code)`：锁任务表；当前进程：`is_thread = tgid != pid`；若 `clear_child_tid != 0` 收集 `(space.share(), clear_child_tid)` 并清该字段；置 `state=Zombie`、`exit_code = code & 0xff`、`in_queue=false`、`pending_pipe=None`；非线程时排空 `fds`：`PipeWrite(id)` 与 `Socket{write_id:id}` 收集到 `closed_pipes`，`PipeRead(id)` 与 `Socket{read_id:id}` 收集到 `closed_reads`；记录 `parent_pid = ppid`。
  - 若 `parent_pid != 0 && !is_thread`：若父进程为 `WaitingChild` 且 `(wait_pid == -1 || wait_pid == current as i32)`：写 `wait_status(code)` 到父 `wait_addr`（若非 0，失败忽略）；设置父 `ctx` 返回 `current as isize`；父 `state=Runnable`、清 `wait_pid=0`、`wait_addr=default`、`woke_parent=true`；若 `woke_parent` 则从 `procs` 移除当前进程并 `enqueue(parent_pid)`。
  - 释放锁后：对 `closed_pipes` 调用 `wake_pipe_readers`，对 `closed_reads` 调用 `wake_pipe_writers`；若存在 `clear_child_tid`：向该地址写 4 字节 `0i32`（经对应 `space.write_user`，失败忽略）并 `futex_wake_addr(addr, usize::MAX)`。
  - 若 `is_thread`：重新锁任务表从 `procs` 移除当前 pid。返回 `Ok(0)`。
- `kill_pid(pid, sig)`：信号范围校验 `(0..=64).contains(&sig)`，否则 `EINVAL`；锁任务表（未初始化 `ESRCH`）：
  - `pid == 0`：目标为当前进程；`pid > 0`：目标为 `pid as usize`；`pid == -1`：对除当前进程外所有非 `Zombie` 进程调用 `kill_pid_locked`（收集管道/读端），释放锁后统一唤醒读写等待者，返回 `Ok(0)`；`pid < -1`：`ESRCH`。
  - 其他目标不在 `procs` → `ESRCH`；目标存在且 `sig == 0` → `Ok(0)`（仅存在性探测，不改变状态）。注意 `pid == -1` 分支在 `sig == 0` 检查之前直接调用 `kill_pid_locked(state,id,sig)`，当前实现下 `sig == 0` 同样会终止这些候选进程（`exit_code = 128 + 0 = 128`）。
  - `sig != 0`（以及其他目标的常规路径）：`kill_pid_locked(state,target,sig)` 后释放锁，按返回的 `closed_pipes`/`closed_reads` 调用 `wake_pipe_readers`/`wake_pipe_writers`，返回 `Ok(0)`。
  - 私有 `kill_pid_locked(state,pid,sig) -> (Vec<usize>, Vec<usize>)`：目标不存在/Zombie 直接返回空；`is_thread = tgid != pid`；`state=Zombie`、`exit_code = 128 + (sig & 0x7f)`、`in_queue=false`、`pending_pipe=None`；非线程排空 fds 收集管道/读端；若 `is_thread` 立即从 `procs` 移除并返回；非线程时按 `exit_current` 相同条件唤醒 `WaitingChild` 父进程（写状态、父 `ctx` 返回 `pid`、父可运行、清等待字段），若唤醒则移除当前 pid 并 `enqueue(parent_pid)`；未唤醒则保留 Zombie 供 `wait4` 回收。
  - 当前没有任何信号处理函数/排队/信号面 mask 状态；非零信号等效于终止/变为僵尸。

## 管道、socketpair 等待与唤醒

```rust
pub fn has_pipe_writer(id: usize) -> bool;
pub fn wait_pipe_read(id: usize, addr: UserAddr, len: usize) -> bool;
pub fn has_pipe_reader(id: usize) -> bool;
pub fn wait_pipe_write(id: usize) -> bool;
pub fn wake_pipe_writers(id: usize);
pub fn wake_pipe_readers(id: usize);
```

- `has_pipe_writer(id)`：锁任务表，扫描非 `Zombie` 进程的 fd：任一 `FdKind::PipeWrite(id)` 或 `FdKind::Socket{write_id:id,..}` 即真。`has_pipe_reader(id)` 对称检查 `PipeRead(id)` 或 `Socket{read_id:id,..}`。
- `wait_pipe_read(id, addr, len) -> bool`：先检查 `has_pipe_writer(id)`，无写端返回 `false`（不改状态）；锁任务表，取当前进程，置 `state=WaitingPipe`、`pending_pipe=Some(PipeWait{id,addr,len,write:false})`；返回 `true`。
- `wait_pipe_write(id) -> bool`：先检查 `has_pipe_reader(id)`，无读端返回 `false`（调用者据此返回 `EPIPE`）；锁任务表，取当前进程，置 `state=WaitingPipe`、`pending_pipe=Some(PipeWait{id,addr:default(),len:0,write:true})`；若存在保存的 `ctx`，调用 `ctx.rewind_sepc(4)`（使系统调用在唤醒后重新执行）；返回 `true`。
- `wake_pipe_writers(id)`：锁任务表查找首个 `state==WaitingPipe` 且 `pending_pipe.write && pending_pipe.id == id` 的进程 pid；释放锁后重新加锁，置该进程 `state=Runnable`、`pending_pipe=None`、`enqueue`；不写返回值（写 syscall 已在 `wait_pipe_write` 时回退 sepc，由重试完成）。
- `wake_pipe_readers(id)`：循环处理：
  - 锁任务表查找首个 `state==WaitingPipe` 且 `pending_pipe.write == false && pending_pipe.id == id` 的进程，记录 `(pid, addr, len)`；无则返回。
  - 释放锁，`count = min(len, 4096)`；`with_vfs(|vfs| { let mut buf=vec![0;count]; let read=vfs.pipe_read(id,&mut buf)?; buf.truncate(read); Some(buf) })`：VFS 失败/未安装 `None` → 返回（等待者保持阻塞，不唤醒）；`eof = data.is_empty() && !has_pipe_writer(id)`；若 `data.is_empty() && !eof`（有写端但暂无数据）→ 返回。
  - 锁任务表取 `procs[pid]`（缺失返回）：若 `!eof`，使用 `proc.space.write_user(addr, &data)` 写入并设置 `proc.ctx` 返回 `data.len()`（写成功）或 `EFAULT.as_isize()`（失败）；若 `eof`，设置 `ctx` 返回 0；置 `state=Runnable`、`pending_pipe=None`、`enqueue(pid)`；释放锁；若 `!data.is_empty()` 调 `wake_pipe_writers(id)`（腾出管道空间）；继续循环唤醒下一个读者。
  - 等待者被唤醒后的 `ctx` 已保存返回值和原 sepc（读 syscall 已推进 4 字节），由调度器恢复。

## 定时睡眠与 futex

```rust
pub fn sleep_current(ms: u64);
pub fn futex_wait(addr: UserAddr, expected: u32, timeout_ms: Option<u64>) -> SyscallResult;
pub fn futex_wake(addr: UserAddr, count: usize) -> SyscallResult;
pub fn futex_requeue(
    addr: UserAddr,
    new_addr: UserAddr,
    wake_count: usize,
    requeue_count: usize,
) -> SyscallResult;
pub fn yield_current() -> SyscallResult;
```

- `sleep_current(ms)`：`ms == 0` 直接返回；`wake_at = current_time_ms().saturating_add(ms)`；锁任务表取当前进程，置 `state=Sleeping`、`sleep_until_ms=wake_at`，若有 `ctx` 设返回 0。调度器在无其他就绪进程时忙等到最近截止时间。不写用户 `nanosleep` 剩余时间。
- `futex_wait(addr, expected, timeout_ms)`：当前进程读取用户地址 `addr` 的 4 字节 LE `u32`（`space.read_user`；无当前进程/无 `space`/读取失败统一 `EFAULT`）；值不等于 `expected` 返回 `EAGAIN`；`timeout_ms == Some(0)` 返回 `ETIMEDOUT`；`deadline = timeout_ms.map(|ms| current_time_ms().saturating_add(ms)).unwrap_or(0)`；锁任务表取当前进程，置 `state=WaitingFutex`、`futex_addr=addr.as_usize()`、`futex_deadline_ms=deadline`，设 `ctx` 返回 0；返回 `Ok(0)`。
- 私有 `futex_wake_addr(addr: usize, count: usize) -> SyscallResult`：锁任务表，取所有 `state==WaitingFutex && futex_addr==addr` 的 pid（`BTreeMap` 遍历顺序），`take(count)`；对每个：置 `Runnable`、清 `futex_addr=0`、`futex_deadline_ms=0`、设 `ctx` 返回 0、`enqueue`；返回 `Ok(woken as isize)`。`futex_wake(addr,count)` 转发。
- `futex_requeue(addr, new_addr, wake_count, requeue_count)`：锁任务表，取所有 `state==WaitingFutex && futex_addr==addr` 的 pid 列表；`wake_n = min(wake_count, len)`，对前 `wake_n` 个置 `Runnable`、清 futex 字段、ctx 返回 0、`enqueue`；剩余列表取 `mute_n = min(requeue_count, remaining)`，对前 `mute_n` 个仅更新 `futex_addr = new_addr`（保持 `WaitingFutex` 与原 deadline）；返回 `Ok((wake_n + mute_n) as isize)`。不比较用户内存（`FUTEX_CMP_REQUEUE` 的期望值比较未实现）。
- `yield_current()`：`with_current_process(|p| p.resched = true)`；返回 `Ok(0)`（无当前进程也返回 `Ok(0)`）。

## 内存系统调用包装与内存访问入口

```rust
pub fn brk_current(addr: UserAddr) -> SyscallResult;
pub fn mmap_current(
    addr: UserAddr,
    len: usize,
    prot: usize,
    flags: usize,
    fd: isize,
    offset: usize,
) -> SyscallResult;
pub fn munmap_current(addr: UserAddr, len: usize) -> SyscallResult;
pub fn mprotect_current(addr: UserAddr, len: usize, prot: usize) -> SyscallResult;
```

- `brk_current(addr)`：`with_current_process(|proc| { let space = proc.space.as_ref().ok_or(EFAULT)?; space.brk(addr).map(|brk| brk.as_usize() as isize) }).unwrap_or(Err(EINVAL))`：无当前进程 `EINVAL`；当前进程无 `space` `EFAULT`；`space.brk` 错误透传；成功返回新/当前 brk 地址。
- `mmap_current(addr,len,prot,flags,fd,offset)`：锁定任务表取当前进程 `space.share()`；决定 `file_path`：若 `flags & MAP_ANONYMOUS != 0` 为 `None`；否则 `fd < 0` → `EBADF`；`proc.get_fd(fd as usize)` 必须为 `FdKind::File{path,..}`，否则 `EBADF`；取 `path.clone()`；释放任务锁。若 `file_path = Some(path)`：`with_vfs(|vfs| vfs.read_file(&path)).flatten()`：`Some(data)` 作为 `file_data`；`None` 时若 `!with_vfs(|vfs| vfs.exists(&path)).unwrap_or(false)`（路径已不存在）则 `file_data = None`（源码注释：`shortcut: unlinked open file mmap falls back to zero pages until inode refs`）；否则返回 `ENOENT`（路径仍存在但读取失败）。匿名时为 `None`。调用 `space.mmap(addr,len,prot,flags,file_data.as_deref(),offset)`。注意该函数先释放任务锁再读 VFS，不违反锁顺序；无当前进程/无 space 返回 `EINVAL`/`EFAULT`（`space = ...ok_or(EFAULT)`）。
- `munmap_current(addr,len)`：`with_current_process(|proc| { let space = proc.space.as_ref().ok_or(EFAULT)?; space.munmap(addr,len) }).ok_or(EINVAL)?`；无当前进程 `EINVAL`；当前进程无 `space` `EFAULT`。
- `mprotect_current(addr,len,prot)`：`perm = UserPerm::from_bits_truncate(prot as u8)`；`with_current_process(|proc| { let space = proc.space.as_ref().ok_or(EFAULT)?; space.mprotect(addr,len,perm) }).ok_or(EINVAL)?`；无当前进程 `EINVAL`；当前进程无 `space` `EFAULT`。

## 锁与所有权不变量汇总

- 进程状态与 fd 表只通过 `TASK_MANAGER` 互斥锁访问；`SharedSpace` 的 `mm` 与 `space` 互斥锁按 `mm -> space` 获取，且持有 `space` 时调用 `AddressSpace::with_user_*` 会在闭包期间额外持有 `ostd` 页帧锁。
- `SharedSpace` 以 `Arc` 在 `Process.space`、本地临时 `share()` 变量间共享；`fork` 生成独立 `AddressSpace` 与克隆的 `MmState`；`CLONE_VM` 线程共享同一 `SharedSpace` 及 `MmState`。
- `Process.ctx` 保存最近一次 syscall 进入时的完整 `TrapFrame`；阻塞路径通过修改 `ctx` 的寄存器返回值或回退 `sepc` 表达唤醒结果与 syscall 重试；`finish_syscall` 在切换时将它复制到 `*frame`。
- `Process` 的 `fds: Vec<Option<FdKind>>` 按值克隆：`fork`/`clone` 子进程获得独立 fd 表与偏移副本，管道/网络端通过引用计数式管道 id/token + 全表扫描 `has_pipe_writer`/`has_pipe_reader` 判定存活；关闭时未检查其他进程副本（由全表扫描判定）。
- 当前无内核抢占；仅协作式切换；无 SMP；信号/定时器 trap 未接入。
