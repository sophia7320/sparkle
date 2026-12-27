# `kernel::task::process`

源文件：`task/process.rs`（`pub(crate) mod process`；本文中 `pub` 项在 `sparkle_kernel` crate 内可见，不属于库的外部公开 API）。模块是内核调度、进程/线程、共享地址空间、等待/唤醒、信号/定时器与内存映射系统调用的实现核心。

## 全局状态与常量

私有常量：`MMAP_BASE: UserAddr = 0x0000_0000_4000_0000`、`MAP_FIXED: usize = 0x10`、`MAP_ANONYMOUS: usize = 0x20`、`MAP_NORESERVE: usize = 0x4000`；`MAX_SINGLE_ALLOC_BYTES = 20 * 1024 * 1024`（固定 20 MiB，单次非保留 `mmap`/`brk` 增长上限与单段 `shmget` 大小上限）；SysV 共享内存常量 `SHM_IPC_CREAT: usize = 0o1000`、`SHM_IPC_RMID: usize = 0`、`SHM_RDONLY: usize = 0o10000`。fd 表上限 `MAX_FDS` 与描述结构位于 `fs::fd`（见 `../fs/fd.md`）。
rlimit/robust/futex 常量：`RLIMIT_COUNT = 16`、`RLIMIT_STACK = 3`、`pub const RLIMIT_NOFILE = 7`、`RLIM_INFINITY = u64::MAX`、`DEFAULT_STACK_RLIMIT = 8 * 1024 * 1024`、`DEFAULT_NOFILE_RLIMIT = 1024`；`FUTEX_TID_MASK = 0x3fff_ffff`、`FUTEX_OWNER_DIED = 0x4000_0000`、`FUTEX_WAITERS = 0x8000_0000`、`ROBUST_LIST_HEAD_SIZE = 24`、`ROBUST_LIST_LIMIT = 128`；调度片 `SCHED_TIMESLICE_US = 5_000`。
私有全局：`static TASK_MANAGER: spin::Lazy<Mutex<Option<TaskManager>>>`；`static TIMER_ARMED_DEADLINE: AtomicU64`（已装载 HAL 定时器的绝对微秒截止时间，`0` 表示未装载）；`static SHM_TABLE: spin::Lazy<Mutex<ShmTable>>`（`ShmTable { next_id: i32, segments: BTreeMap<i32, ShmSegment> }`，`ShmSegment { key: i32, size: usize, frames: Vec<Arc<FrameTracker>> }`，`next_id` 初值 1）保存全局 SysV 共享内存段。

私有 clone 标志（crate 内常量）：

```rust
const CLONE_FILES: usize = 0x400;
const CLONE_VM: usize = 0x100;
const CLONE_THREAD: usize = 0x1_0000;
const CLONE_SETTLS: usize = 0x8_0000;
const CLONE_PARENT_SETTID: usize = 0x10_0000;
const CLONE_CHILD_CLEARTID: usize = 0x20_0000;
const CLONE_CHILD_SETTID: usize = 0x100_0000;
```

内部标志：`pub const CLONE_REPLACE: usize = 1 << 63;`（让 `clone` 路径执行 `execve` 替换当前镜像）。

信号相关公开常量与私有常量：

```rust
pub const SIG_DFL: usize = 0;
pub const SIG_IGN: usize = 1;
pub const SA_ONSTACK: usize = 0x0800_0000;
pub const SA_NODEFER: usize = 0x4000_0000;

const SIGKILL: i32 = 9;   // SIGKILL (9)
const SIGSEGV: i32 = 11;  // SIGSEGV (11)
const SIGCHLD: i32 = 17;  // SIGCHLD (17)
const SIGALRM: i32 = 14;  // SIGALRM (14)
const SIGSTOP: i32 = 19;  // SIGSTOP (19)

fn sig_bit(signo: i32) -> u64; // 1..=64 -> 1 << (signo-1)，其他 0
fn default_ignored(signo: i32) -> bool; // 17 | 18 | 23 | 28 (SIGCHLD/SIGCONT/SIGURG/SIGWINCH)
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
    vmas: BTreeMap<usize, LazyVma>, // 已登记映射范围（按起始地址；匿名延迟与 SysV 共享）
    resident: BTreeSet<usize>,      // 已通过 map_lazy_page 物化的页起始地址
    shm_regions: BTreeMap<usize, usize>, // SysV 共享挂接范围（起始→结束，按挂接地址）
}

struct SharedSpaceInner {
    space: Mutex<AddressSpace>, // ostd 用户地址空间（内部含页表/COW 元数据）
    mm: Mutex<MmState>,         // 内核侧 mmap/brk 元数据
}
```

`MmState` 私有方法：`new(brk_start)`（`brk=brk_start`、`mmap_next=MMAP_BASE`、vmas/resident/shm_regions 空）、`vma_perm(page) -> Option<UserPerm>`（取覆盖 page 的最近 VMA 权限）、`remove_vmas_range(start,end)`（删除/裁剪相交 VMA，保留范围外左右片段）、`set_vma_perms(start,end,perm)`（按区间切分并为覆盖部分设置权限）、`overlaps(start,end) -> bool`、`map_lazy_page(space,page,need) -> bool`、`map_lazy_range(space,addr,len,need) -> bool`、`unmap_range(space,start,end)`、`mprotect_range(space,start,end,perm) -> bool`。私有自由函数 `gaps_in(vmas,start,end) -> Vec<(usize,usize)>` 计算 `[start,end)` 内未被任何 VMA 覆盖的区间；`align_up_page(UserAddr) -> Option<UserAddr>`；`unmap_mapped_pages(space,start,end)` 逐页解除映射（用于 `brk`/`mmap`/`shmdt` 与挂接失败回滚）；`next_mmap_addr(base,total)` 页对齐分配起始并跳过与 `kernel_identity_range()` 相交的区间、校验 `USER_VA_LIMIT`；`overlaps_kernel_identity(start,end)` 判断范围与内核 identity 区间相交。

`map_lazy_page`：页已 resident → `false`；无覆盖 VMA → `false`；VMA 权限为空 → `false`；`need=Some(perm)` 时：`need == READ` 允许 VMA 有 `READ` 或 `WRITE`，其他 need 要求 VMA 权限包含 need，不满足返回 `false`；调用 `space.map_user_page(UserAddr(page), perm)`（失败 `false`），成功后插入 `resident` 并返回 `true`。
`map_lazy_range`：`len==0` 为 `true`；`end = start.checked_add(len)` 溢出 `false`；逐页（从 `start` 向下页对齐到 `end`）：未 resident 且存在 VMA 时调用 `map_lazy_page(page, Some(need))`，任一失败返回 `false`。覆盖 `PROT_NONE`（空权限）VMA 的范围会因 `map_lazy_page` 失败而使访问闭包失败。
`unmap_range`：先对与 `shm_regions` 相交的区间调用 `unmap_mapped_pages` 解除共享映射页（不移除 `shm_regions` 登记）；再对 `resident` 中位于 `[start,end)` 的页调用 `space.unmap_user_page` 并从 resident 移除；之后对 `gaps_in(vmas,start,end)` 中每个 gap 的每页调用 `space.unmap_user_page`；最后 `remove_vmas_range`。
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

- `new`：构造 `MmState::new(brk_start)`，为用户栈未预映射区间 `[USER_STACK_TOP - USER_STACK_PAGES*PAGE_SIZE, USER_STACK_TOP - USER_STACK_EAGER_PAGES*PAGE_SIZE)` 插入 `LazyVma`（`READ | WRITE`），并把顶部 16 个预映射栈页登记到 `resident`；随后将 `AddressSpace` 与该 `MmState` 放入 `Arc<SharedSpaceInner>`。每个进程只立即占用 64 KiB 栈帧，其余 960 KiB 在栈增长或内核用户拷贝时按需映射零页。
- `fork`：先锁 `mm` 再锁 `space`，调用 `space.fork()`（COW 子地址空间；`shared=true` 的 SysV 共享映射在子空间以同一帧保持共享与权限；失败 `None`），克隆 `MmState`（含 `shm_regions` 与 VMA），返回新的 `SharedSpace`（子任务独立页表与 mmap/brk/挂接状态，普通页帧 COW 共享，共享映射帧保持真正共享）。
- `activate`：读取 `SharedSpaceInner.root`；若与 `ACTIVE_ROOT` 相同则直接返回，否则锁 `space` 调用 `AddressSpace::activate()`（切换当前根页表并刷新 TLB）并更新 `ACTIVE_ROOT`。
- `root_phys_addr`：返回 `SharedSpaceInner.root` 缓存的根页表物理地址，不获取页表锁。
- `with_user_read`：加锁顺序 `mm` → `space`；`mm.map_lazy_range(&mut space, addr, len, UserPerm::READ)` 失败返回 `None`；随后 `drop(mm)`，在仍持有 `space` 互斥锁时调用 `space.with_user_read(addr,len,f)`；`space.with_user_read` 的页帧锁在闭包期间持有，闭包不得阻塞/重入/获取其他全局锁。
- `with_user_write`：同上但 need `UserPerm::WRITE`，调用 `space.with_user_write(addr,len,f)`，闭包接收 `&mut [&mut [u8]]`。
- `read_user`：基于 `with_user_read`，以逐字节迭代器 `flat_map`/`zip` 填充 `data`，闭包返回所有目标字节恰好填满；整体 `unwrap_or(false)`。
- `write_user`：基于 `with_user_write`，逐字节 `zip` 写入 `data`，闭包返回所有源字节恰好消费；`unwrap_or(false)`。
- `handle_fault`：锁 `mm` 与 `space`；先 `space.resolve_cow(va)`，成功返回 `true`；否则 `page = va & !(PAGE_SIZE-1)`，`mm.map_lazy_page(&mut space, page, None)`。
- `handle_lazy_fault`：锁 `mm` 与 `space`；只对页对齐地址调用 `mm.map_lazy_page(..., None)`，不先尝试 COW。
- `attach_shared(&self, frames: &[Arc<FrameTracker>], perm: UserPerm, addr_hint: UserAddr) -> SyscallResult`（私有）：`frames` 为空返回 `EINVAL`；`total = frames.len() * PAGE_SIZE`（溢出 `ENOMEM`）。锁 `mm`：`addr_hint != 0` 时向下页对齐到 4 KiB，`end` 溢出返回 `EINVAL`，若 `end > USER_VA_LIMIT`、与内核 identity 区间相交或 `mm.overlaps(start,end)` 返回 `EINVAL`；`addr_hint == 0` 时经 `allocate_mmap_addr(&mm,total)` 从 `mm.mmap_next` 扫描空隙选择目标（失败 `ENOMEM`）。随后再次校验目标 `end <= USER_VA_LIMIT` 且不与内核 identity 相交（失败 `ENOMEM`）；锁 `space` 对每帧调用 `space.map_shared_frame(target + index*PAGE_SIZE, perm, Arc::clone(frame))`，任一失败则用 `unmap_mapped_pages` 回滚已映射前缀并返回 `ENOMEM`。成功后插入 `LazyVma { end, perm }`、登记 `shm_regions[target] = end`、把 `mm.mmap_next` 推进到 `max(mmap_next,end)`，返回挂接地址。
- `detach_shared(&self, addr: UserAddr) -> SyscallResult`（私有）：要求 4 KiB 对齐否则 `EINVAL`；锁 `mm` 从 `shm_regions` 按精确起始地址取出结束地址（不存在返回 `EINVAL`）；锁 `space` 调 `unmap_mapped_pages(addr,end)` 解除范围页（释放对应 `Arc<FrameTracker>` 引用），移除 `resident` 中该范围的记录并 `remove_vmas_range(addr,end)`；返回 `Ok(0)`。不修改全局 `SHM_TABLE`。
- 私有内存系统调用实现：
  - `brk(&self, addr: UserAddr) -> Result<UserAddr, Errno>`：`addr==0` 返回当前 `mm.brk`；`addr < mm.brk_start` 返回当前 `mm.brk`（钳制）；`addr > mm.brk` 时计算 `delta = addr - mm.brk`，若 `delta > MAX_SINGLE_ALLOC_BYTES` 或 `addr > USER_VA_LIMIT` 则保持原 `mm.brk` 返回成功；否则从 `align_up_page(mm.brk)` 到 `align_up_page(addr)` 逐页 `map_user_page(READ|WRITE)`，任一页失败时通过 `unmap_mapped_pages` 回滚本次已映射的前缀并返回 `Ok(mm.brk)`；全部成功则 `mm.brk = addr` 返回 `Ok(addr)`。缩小 brk 只更新 `mm.brk`，不解除映射。
  - `mmap(&self, addr, len, prot, flags, file_data: Option<&[u8]>, offset) -> SyscallResult`：要求 `len != 0`、`addr.is_aligned_4k()`、`offset % PAGE_SIZE == 0`，否则 `EINVAL`；`page_count=len.div_ceil(PAGE_SIZE)`、`total=page_count*PAGE_SIZE`（`ENOMEM` 溢出）；`reserved = prot == 0 || flags & MAP_NORESERVE != 0`；`!reserved && total > MAX_SINGLE_ALLOC_BYTES`（20 MiB）返回 `ENOMEM`；`perm = UserPerm::from_bits_truncate(prot as u8)`。目标地址：`MAP_FIXED` 且 `addr != 0` 直接使用 `addr`；`addr != 0` 且非 `MAP_FIXED` 在其区间不与现有 VMA 重叠时使用 `addr`；`addr == 0` 或非 `MAP_FIXED` 与现有 VMA 重叠时经 `allocate_mmap_addr(&mm,total)` 从 `mm.mmap_next` 页对齐扫描空隙并跳过与 `kernel_identity_range()` 相交的区间。`end=target+total` 溢出或 `end > USER_VA_LIMIT` 或与内核 identity 区间相交返回 `ENOMEM`。若 `flags & MAP_FIXED != 0`：先 `mm.unmap_range(&mut space,target,end)`。若 `file_data=Some(data)`：对 target..end 每页 `map_user_page(perm|WRITE)`（失败 `ENOMEM` 并回滚已映射前缀）；若 `offset<data.len()`，拷贝 `min(data.len()-offset,total)` 字节到用户 `target`（`write_user` 失败 `EFAULT` 并回滚 `target..end`）；随后每页 `set_user_page_perm(perm)`（失败 `EFAULT` 并回滚 `target..end`）；不登记 VMA（文件映射立即驻留）。否则（匿名）：在 `mm.vmas` 插入 `LazyVma{end,perm}`（访问时才分配物理页）。仅当 `addr == 0` 时执行 `mm.mmap_next = max(mm.mmap_next, end)`，返回 `target` 地址。匿名映射不校验 `prot` 全零；后续访问被 `map_lazy_page` 拒绝；`MAP_FIXED` 会先清除目标范围旧映射（resident + gaps）再安装。
  - `munmap(&self, addr, len) -> SyscallResult`：要求 `addr.is_aligned_4k()` 且 `len != 0` 否则 `EINVAL`；`total` 向上页对齐（溢出 `EINVAL`）；`end=addr+total`（溢出 `EINVAL`）；锁 `mm`/`space` 调 `mm.unmap_range(&mut space, addr,end)`；`Ok(0)`。不要求范围内存在映射。
  - `mprotect(&self, addr, len, perm) -> SyscallResult`：要求 `addr.is_aligned_4k()` 否则 `EINVAL`；`len==0` 返回 `Ok(0)`；向上页对齐并将 `end` checked（溢出 `EINVAL`）；锁 `mm`/`space` 调 `mm.mprotect_range`，失败 `Err(EFAULT)`；`Ok(0)`。

## 文件描述符与进程状态

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Runnable,
    WaitingChild,
    WaitingPipe,
    Sleeping,
    WaitingFutex,
    WaitingPoll,
    WaitingSignal,
    Zombie,
}

/// 用户态信号处置表项。
#[derive(Clone, Copy, Default)]
pub struct SigAction {
    pub handler: usize,
    pub flags: usize,
    pub restorer: usize,
    pub mask: u64,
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
    pub ctx: Option<Box<TrapFrame>>,
    pub cwd: String,
    pub comm: String,
    pub exe_path: String,
    pub fds: FdTable,
    pub wait_pid: i32,
    pub wait_addr: UserAddr,
    pub pending_pipe: Option<PipeWait>,
    pub sleep_until_ms: u64,
    pub futex_addr: usize,
    pub futex_deadline_ms: u64,
    pub poll_active: bool,
    pub poll_deadline_ms: u64,
    pub sigwait_set: u64,
    pub sigwait_info: UserAddr,
    pub sigwait_deadline_ms: u64,
    pub sig_actions: [SigAction; 65],
    pub sig_mask: u64,
    pub sig_pending: u64,
    sig_codes: [i32; 65], // 私有：各信号最近 si_code
    sig_pids: [usize; 65], // 私有：各信号最近发送方 tgid（si_pid）
    pub altstack: SignalAltStack,
    pub alarm_next_us: u64,
    pub alarm_interval_us: u64,
    pub clear_child_tid: UserAddr,
    pub resched: bool,
    pub suppress_resched: bool,
    pub wake_grace: u32,
    pub jump_to_user: bool,
    pub priority: i32,
    pub in_queue: bool,
    pub rlimits: [(u64, u64); 16],
    pub robust_list: UserAddr,
}
```

- `Process.fds: FdTable` 保存每进程 fd 槽表；槽对象为 `fs::fd::FileObject`，包括 `Stdin`/`Stdout`/`Stderr`、`File(Arc<FileDescription>)`、`Dir(Arc<FileDescription>)`、`PipeRead`/`PipeWrite`、`SocketPair` 与 `Socket(token)`。文件/目录槽共享打开文件描述（偏移/标志/脱链目标）；`CLONE_FILES` 共享同一 `FdTable` 槽表，默认 `fork` 复制槽位但共享描述。具体槽表/描述/关闭事件与 fd 操作契约见 [../fs/fd.md](../fs/fd.md)。
- `ProcState`：`Runnable` 就绪；`WaitingChild` 等待子进程；`WaitingPipe` 阻塞于管道读/写；`Sleeping` 定时睡眠；`WaitingFutex` 阻塞于 futex 或网络阻塞重试（`futex_addr=net::WAKE_ID`）；`WaitingPoll` 阻塞于 `ppoll` 等待（`poll_active=true`）；`WaitingSignal` 阻塞于 `rt_sigtimedwait`；`Zombie` 已退出待回收（非线程）；线程退出时直接移除不入僵尸表。
- `SigAction`：`handler` 为用户函数地址/`SIG_DFL`/`SIG_IGN`；`flags` 当前识别 `SA_ONSTACK`、`SA_NODEFER`；`restorer` 仅保存/回传，不作为 trampoline 地址（固定使用 HAL 的 `SIGRETURN_TRAMPOLINE_VA`）；`mask` 为处理函数执行期间附加屏蔽位（bits 0..63 对应信号 1..64）。
- `Process::new(pid, ppid, space, ctx, cwd)`（私有）：`tgid=pid`、`state=Runnable`、`exit_code=0`、`comm="init"`、`exe_path="/init"`、`fds=FdTable::stdio()`（槽 0/1/2 为 `Stdin`/`Stdout`/`Stderr`，`FD_CLOEXEC=false`）、`wait_pid=0`、`wait_addr=default`、`pending_pipe=None`、`sleep_until_ms=0`、`futex_addr=0`、`futex_deadline_ms=0`、`poll_active=false`、`poll_deadline_ms=0`、`sigwait_set=0`、`sigwait_info=default`、`sigwait_deadline_ms=0`、`sig_actions=[SigAction::default();65]`、`sig_mask=0`、`sig_pending=0`、`sig_codes=[0;65]`、`sig_pids=[0;65]`、`altstack=SignalAltStack::default()`、`alarm_next_us=0`、`alarm_interval_us=0`、`clear_child_tid=default`、`resched=false`、`suppress_resched=false`、`jump_to_user=false`、`priority=0`、`in_queue=false`、`rlimits=default_rlimits()`、`robust_list=default`。

## 调度队列、任务管理器与定时器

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
    deferred_space: Option<SharedSpace>, // 私有：退出空间延迟释放
}

pub struct ProcInfo {
    pub pid: usize,
    pub ppid: usize,
    pub state: char, // 'R'/'S'/'Z'
    pub comm: String,
}
```

- `SchedEntry::cmp`：先按 `priority` 降序（高优先级先出堆），再按 `seq` 升序（早入队先出），再按 `pid` 升序。无公开构造器；由 `TaskManager::enqueue` 创建。
- `TaskManager` 私有方法：
  - `enqueue(&mut self, pid)`：仅当进程存在、`state == Runnable` 且 `!in_queue` 时置 `in_queue=true`，以 `(priority, next_seq, pid)` 入队，`next_seq` wrapping 递增。
  - `has_other_runnable(&self, pid) -> bool`：队列中存在 `entry.pid != pid` 且对应进程 `state == Runnable && in_queue` 的条目。
  - `dequeue_runnable(&mut self) -> usize`：弹出堆项、清对应 `proc.in_queue=false`、丢弃已删除 pid 的过期项，仅返回 `state == Runnable` 的 pid；无可运行任务时返回 `usize::MAX`。
- `default_rlimits()`：全部 `RLIMIT_COUNT` 项为 `(RLIM_INFINITY, RLIM_INFINITY)`，覆盖 `RLIMIT_STACK(3) = (8 MiB, RLIM_INFINITY)` 与 `RLIMIT_NOFILE(7) = (1024, 1024)`；`fork`/`clone` 继承父表。
- `deferred_space`：当前进程退出或被杀时取出的旧 `SharedSpace` 暂存于此，在下一次 `resume_process_locked` 切换到另一任务后于任务锁外释放（避免在锁持有期间执行地址空间析构）；由 `start_init` 初始化为 `None`。
- 关闭事件由 `fs::fd::CloseEvents`（字段 `wake_readers`/`wake_writers`/`net_tokens`）收集；`CloseEvents::record(&FileObject)` 记录槽对象产生的管道/网络唤醒，`append` 合并，`wake(&mut self)` 在释放任务表锁后唤醒管道读者/写者、清理无写者的 net socket 并调用 `net::wake_net()`（见 `../fs/fd.md`）。私有 `earliest_deadline_us(state) -> Option<u64>` 返回所有非 `Zombie` 进程的最近截止时间（微秒）：`alarm_next_us`（非 0）、`Sleeping` 的 `sleep_until_ms * 1000`、`WaitingFutex` 的 `futex_deadline_ms * 1000`、`WaitingPoll` 的 `poll_deadline_ms * 1000`、`WaitingSignal` 的 `sigwait_deadline_ms * 1000` 的最小值。
- `pub fn rearm_timer()`：先在任务表锁内计算 `earliest_deadline_us` 与“当前 `Runnable` 进程是否存在可投递 pending 信号（`sig_pending & !sig_mask != 0` 或 `SIGKILL` pending）”；两者都不存在时直接按需确认并清零 `TIMER_ARMED_DEADLINE`，不读取时钟。存在截止或信号 tick 时才读取 `current_time_us`：有信号 tick 时 tick = `now + SCHED_TIMESLICE_US`；取 `earliest.min(tick)`（仅存在其一时取其一）。与 `TIMER_ARMED_DEADLINE` 比较：有最早截止且（从未装载、早于当前装载、或当前装载已过期）时调用 `ostd::hal::set_next_timer_after_us(delta_us.max(1))` 并记录；无截止且此前已装载时调用 `ostd::hal::acknowledge_timer_interrupt()` 并清零。公平性由系统调用返回时的重调度请求提供，tick 不对普通单线程进程周期性触发抢占。
- 私有 `expire_timers_locked(state) -> bool`：遍历 `state.procs.iter_mut()` 中的所有非 `Zombie` 进程；仅在实际检查 alarm/sleep/futex/poll/sigwait 截止时间时通过局部 `LazyClock` 读取一次当前时间（同一次遍历内复用微秒与毫秒值），无定时器时不调用 HAL 时钟；仅在进程由非 `Runnable` 转为 `Runnable` 时收集 pid 并在遍历结束后 `enqueue`，不分配全量 pid 列表：
  - `alarm_next_us != 0 && alarm_next_us <= now_us`：置 `sig_pending |= sig_bit(SIGALRM)`；若 `alarm_interval_us != 0`，下一触发 = `alarm_next_us + interval`（不晚于当前时间则重设为 `now_us + interval`），否则清 `alarm_next_us=0`。
  - `Sleeping` 且 `sleep_until_ms <= now_ms`：清 `sleep_until_ms=0`，置 `Runnable`。
  - `WaitingFutex` 且 `futex_deadline_ms != 0 && <= now_ms`：仅当 `futex_addr != crate::net::WAKE_ID` 时设置 `ctx` 返回 `ETIMEDOUT.as_isize()`；清 `futex_addr`/`futex_deadline_ms`，置 `Runnable`（`WAKE_ID` 的网络/pselect 重试超时由调用者重跑后按 `poll_deadline_ms` 过期处理）。
  - `WaitingPoll` 且 `poll_deadline_ms != 0 && <= now_ms`：置 `Runnable`（`ppoll`/`pselect6` 重跑后按 `poll_active`/deadline 判断过期）。
  - `WaitingSignal` 且 `sigwait_deadline_ms != 0 && <= now_ms` 且无匹配 pending（先尝试 `complete_sigwait_locked`）：设置 `ctx` 返回 `EAGAIN`，清 `sigwait_set`/`sigwait_info`/`sigwait_deadline_ms`，置 `Runnable`。
  - 若存在未屏蔽的 pending 或 `SIGKILL` pending 且进程非 `Runnable`，调用私有 `interrupt_blocked_proc(proc)`（将其转为 `Runnable` 并设置 `EINTR` 等，见下）；对由非 `Runnable` 变 `Runnable` 的进程 `enqueue`，返回是否发生过唤醒。
- 私有 `interrupt_blocked_proc(proc) -> bool`（被信号打断时的返回规则）：
  - `Sleeping`：清 `sleep_until_ms`，设 `ctx` 返回 `EINTR`，置 `Runnable`。
  - `WaitingFutex`：若 `futex_addr == net::WAKE_ID`，对 `ctx` `advance_sepc(4)`（撤销 `block_retry_until` 的 rewind）并设返回 `EINTR`，清 `poll_active`/`poll_deadline_ms`；否则设 `ctx` 返回 `EINTR`；清 `futex_addr`/`futex_deadline_ms`，置 `Runnable`。
  - `WaitingPipe`：若 `pending_pipe.write` 为真（写等待曾 `rewind_sepc(4)`），对 `ctx` `advance_sepc(4)`；设 `ctx` 返回 `EINTR`；清 `pending_pipe`，置 `Runnable`。
  - `WaitingPoll`：对 `ctx` `advance_sepc(4)`（撤销 `block_waiting_poll` 的 rewind），设返回 `EINTR`，清 `poll_active`/`poll_deadline_ms`，置 `Runnable`。
  - `WaitingChild`：设 `ctx` 返回 `EINTR`，清 `wait_pid`/`wait_addr`，置 `Runnable`。
  - `WaitingSignal`：设 `ctx` 返回 `EINTR`，清 `sigwait_set`/`sigwait_info`/`sigwait_deadline_ms`，置 `Runnable`。
  - 其他状态返回 `false`。

## 启动入口

```rust
pub fn start_init() -> !;
```

- 私有 `load_init() -> Option<(LoadedElf, UserAddr)>`：`with_vfs(|vfs| vfs.read_file("/init"))??` 读 `/init`；闭包 `read_file = |path| with_vfs(|vfs| vfs.read_file(path)).flatten()`；`elf::load_elf(&bytes, &mut read_file)?`；`elf::setup_user_stack(&mut loaded, &["/init"])?`。
- `start_init`：调用 `load_init()`，失败记录 `init: failed to load /init` 并 `crate::hal::exit(1)`；初始化 `TASK_MANAGER` 为 `Some(TaskManager{procs:空, queue:空, current:0, next_pid:2, next_seq:0})`；创建 PID 1：`Process::new(1, 0, SharedSpace::new(loaded.space, loaded.brk_start), None, "/")`；取 `space.activate()` 与 `root = space.root_phys_addr()`（缺失/缺失地址空间则记录错误并 `exit(1)`）；插入 `procs[1]`、`current=1`；调用 `ostd::hal::enable_timer_interrupt()` 启用 supervisor timer 中断；调用 `ostd::task::enter_user_root_phys(root, loaded.entry, sp)` 进入用户态不返回。`loaded.entry` 为最终入口（含解释器时解释器入口）；初始 `ctx` 为 `None`（直接以硬件入口进入用户态）；后续时间片/信号投递依赖 timer trap 与 `handle_timer_interrupt`。

## trap/syscall 调度、定时抢占与信号投递

```rust
pub fn prepare_syscall(frame: &mut TrapFrame);
pub fn handle_timer_interrupt(frame: &mut TrapFrame);
pub fn handle_user_fault(frame: &mut TrapFrame);
pub fn finish_syscall(frame: &mut TrapFrame, result: isize);
pub fn handle_page_fault(va: UserAddr) -> bool;
pub fn handle_lazy_page_fault(va: UserAddr) -> bool;
```

- `prepare_syscall(frame)`：锁 `TASK_MANAGER`；若已初始化且当前 pid 对应进程存在：若进程有 `space` 调用 `space.activate()`；`proc.ctx = Some(*frame)`（`TrapFrame` 为 `Copy`）。`frame` 的 `sepc` 已被 trap 入口 `advance_sepc(4)` 推进到 syscall 下一条指令。无任务管理器/当前进程时静默返回。
- 私有 `deliver_pending_locked(state, pid, frame, closed) -> bool`：从保存的 `proc.sig_pending` 选择最低位可投递信号（`deliverable = (sig_pending & !sig_mask) | (sig_pending & sig_bit(SIGKILL))`）；逐次循环处理：
  1. 进程不存在或 `Zombie` → `false`；无可投递信号 → `true`。
  2. `signo = deliverable.trailing_zeros() + 1`（1..=64）；取 `action = sig_actions[signo]`。
  3. `signo == SIGKILL` 或（`action.handler == SIG_DFL && !default_ignored(signo)`）：调用私有 `force_kill_locked(state, pid, signo)`（置 `Zombie`、`exit_code=128+(sig&0x7f)`、若 fd 表非共享则排空并记录关闭事件、唤醒等待父进程、通知 `SIGCHLD` 等；线程立即移除），合并 `CloseEvents`，返回 `false`。
  4. `fatal = matches!(signo, 4 | 7 | 8 | 11)`（SIGILL/SIGBUS/SIGFPE/SIGSEGV）。若 `!fatal && (handler == SIG_IGN || (handler == SIG_DFL && default_ignored(signo)))`：清除该 pending 位并继续循环（忽略）。
  5. 取进程 `space`（`SharedSpace::share`；缺失则 `force_kill_locked(..., SIGSEGV)` 并返回 `false`）；锁外/持有任务锁读取 `sig_mask`、`altstack` 与 `action`。
  6. 栈选择：`use_alt = action.flags & SA_ONSTACK != 0 && altstack.flags == 0 && altstack.size != 0`；`base_sp = if use_alt { altstack.sp.saturating_add(altstack.size) } else { frame.sp().as_usize() }`；`frame_addr = (base_sp.checked_sub(RT_SIGFRAME_SIZE)?) & !0xf`；`uc_addr = frame_addr + RT_SIGFRAME_UC_OFFSET`；任一溢出触发 `force_kill_locked(SIGSEGV)` 并返回 `false`。
  7. 构造 `SignalInfo { signo, errno: 0, code: proc.sig_codes[signo], pid: proc.sig_pids[signo] as u32 }`（`code` 由 `kill_pid` 参数决定：`kill` 为 `SI_USER=0`，`tkill`/`tgkill` 为 `SI_TKILL=-6`；`pid` 为发送方进程 `tgid`），调用 HAL 的 `encode_rt_sigframe(frame, info, proc.sig_mask, proc.altstack)`（帧内 `siginfo_t` 偏移 0/4/8/16 写入 signo/errno/code/pid）；编码失败则清除该 pending 位并继续循环；编码成功则 `space.write_user(frame_addr, &bytes)`（失败触发 `force_kill_locked(SIGSEGV)` 并返回 `false`）。
  8. 清除该信号 pending 位；若未设 `SA_NODEFER` 则把该信号位加入 `sig_mask`；`sig_mask |= action.mask`；清 `sig_mask` 中的 `SIGKILL`/`SIGSTOP` 位。
  9. 设置用户现场：`frame.set_syscall_arg(0, signo)`、`set_syscall_arg(1, frame_addr)`、`set_syscall_arg(2, uc_addr)`、`set_ra(SIGRETURN_TRAMPOLINE_VA)`、`set_sepc(action.handler)`、`set_sp(frame_addr)`、`set_user_interrupts_enabled(true)`；返回 `true`。信号处理函数返回时由映射在 `SIGRETURN_TRAMPOLINE_VA` 的 `rt_sigreturn` trampoline 触发 `rt_sigreturn`（`sigreturn_current` 恢复帧）。
  10. 说明：代码对 `fatal` 集合不进入第 4 步的忽略分支；其默认动作（`SIG_DFL`）已在第 3 步强制终止，若显式设置 `SIG_IGN` 则仍会走帧构造路径（未额外拦截）。未使用的 `restorer` 字段不回写 trampoline。
- 私有 `resume_process_locked(state, pid, frame, closed) -> bool`：取 `procs[pid]` 与 `ctx`（缺失则记录 `scheduler: ...` 并 `hal::exit(1)`）；`*frame = ctx`；激活该进程 `space`；若 `state.deferred_space` 有旧 `SharedSpace` 则 `take()` 后在此释放；调用 `deliver_pending_locked`；存活则 `proc.ctx = Some(*frame)` 并返回 `true`，被信号杀死返回 `false`。
- `handle_timer_interrupt(frame)`：先 `ostd::hal::acknowledge_timer_interrupt()` 与清零 `TIMER_ARMED_DEADLINE`；循环：
  - 锁 `TASK_MANAGER`；未初始化则解锁、`rearm_timer()` 并返回；调用 `expire_timers_locked(state)`。
  - 若当前进程 `state == Runnable`：保存 `proc.ctx = Some(*frame)`；调用 `deliver_pending_locked(state,current,frame,&mut closed)`：存活则再保存 `proc.ctx`，`state.enqueue(current)`；若 `dequeue_runnable()` 取到 next：若 `next == current` 标记 `returned=true`（继续用当前 `frame` 返回用户态），否则 `state.current=next`、`next_pid=Some(next)`；若队列无项则 `returned=true`。
  - 若未 `returned` 且未选出 `next_pid`：当前进程仍为 `Runnable` 时先入队；尝试 `dequeue_runnable()`；否则若 `earliest_deadline_us(state)` 为 `Some` 计算当前距截止的 `wait_us`；否则 `exit_now=true`。
  - 释放锁后 `closed.wake()`；`returned` 为真则 `rearm_timer()` 后返回；`exit_now` 则 `crate::hal::exit(0)`；`wait_us` 有值时以 `busy_wait_ms(delay_us.div_ceil(1000).max(1))` 忙等后继续循环；否则若选到 `next_pid`，锁表调用 `resume_process_locked`，锁外 `closed.wake()`，存活则 `rearm_timer()` 返回，否则继续循环。定时中断在用户态被抢占后由该函数更新 `frame` 并交付 pending 信号或切换进程。
- `handle_user_fault(frame)`：
  - 若 `RT_SIGFRAME_SIZE == 0`（不支持信号帧的配置）：打印 `user page fault: cause=... sepc=... stval=...` 并 `crate::hal::exit(1)`。
  - 否则锁任务表（当前进程存在时）置 `proc.sig_pending |= sig_bit(SIGSEGV)`、`proc.ctx = Some(*frame)`，调用 `deliver_pending_locked(state,current,frame,&mut closed)`；存活则保存 `proc.ctx`，否则标记 `terminated`。释放锁后 `closed.wake()`；若 `terminated` 调 `finish_syscall(frame, 0)`，否则 `rearm_timer()`。
- `finish_syscall(frame, result)`：syscall 收尾/调度循环（`pending_result: Option<isize>` 初值为 `Some(result)`）：
  1. 锁 `TASK_MANAGER`；未初始化：若 `pending_result` 仍有值则 `frame.set_syscall_return(r)`，`rearm_timer()` 并返回。
  2. 取当前进程；`jump_to_user` 为真：清标志、把 `proc.ctx` 写入 `*frame`、激活 `space`、`pending_result=None`、`deliver_now=true`（`execve` 新镜像不接收旧 syscall 返回值）。
  3. 否则若 `pending_result` 有值且进程 `state == Runnable`：取 `r` 写 `frame.set_syscall_return(r)`，保存 `proc.ctx=Some(*frame)`；若 `proc.suppress_resched` 为真（控制台写等抑制节流）则清 `suppress_resched`/`resched`、`suppress_next=true`、`deliver_now=true`；否则若 `proc.resched` 则清标志、`enqueue_current=true, need_schedule=true`（显式重调度请求总是让出，不要求有其他就绪任务）；否则若 `proc.wake_grace > 0` 则减一并设 `suppress_next=true`、`deliver_now=true`；否则 `deliver_now=true`。其他情况：`pending_result=None`、`need_schedule=true`（阻塞/僵尸/缺失进程）。
  4. 若 `deliver_now`：`woke = expire_timers_locked(state)`；`deliver_pending_locked(state,current,frame,&mut closed)`：存活则保存 `proc.ctx=Some(*frame)`，若 `!suppress_next && (woke || state.has_other_runnable(current))` 则 `enqueue_current=true, need_schedule=true`，否则 `returned=true`（无其他就绪/唤醒，直接返回当前 frame）；被信号杀死则 `need_schedule=true, enqueue_current=false`。
 5. 若 `need_schedule && !returned`：按 `enqueue_current` 入队当前进程；`expire_timers_locked(state)`；`dequeue_runnable()` 选 `next_pid`（更新 `state.current`）；否则 `earliest_deadline_us` 给出 `wait_us`；否则 `exit_now=true`。
  6. 释放锁；`closed.wake()`；`returned` 则 `rearm_timer()` 返回；`exit_now` 则 `crate::hal::exit(0)`；`wait_us` 有值则 `busy_wait_ms(ceil ms max 1)` 后继续循环；`next_pid` 有值则重新锁表 `resume_process_locked`，锁外 `closed.wake()`，存活则 `rearm_timer()` 返回，否则 `pending_result=None` 继续循环。
  - 说明：调度切入通过恢复 `TrapFrame` 到 `frame` 完成；定时抢占可发生在用户态，syscall 阻塞时由定时器中断/事件唤醒后按上述循环恢复。`request_resched()`（置 `resched=true`）用于 `sched_yield` 与管道写入；`suppress_resched()`（置 `suppress_resched=true`）用于控制台写批量输出，避免每次 `write` 都触发上下文切换。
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

- `with_current_process`：锁 `TASK_MANAGER`；未初始化/无当前 pid 对应进程返回 `None`；否则调用 `f(&mut Process)` 返回 `Some(R)`。闭包内禁止阻塞或重入；锁顺序见顶层 README（`TASK_MANAGER -> SharedSpace`；`NET` 在任务锁之前获取，`RootFs` 组件锁仅 `ProcFs` 路径在任务锁之前获取）。
- `current_pid`：当前进程 `tgid as isize`，无进程 `EINVAL`；`current_tid`：当前进程 `pid as isize`，无进程 `EINVAL`；`current_ppid`：`ppid as isize`，无进程 `EINVAL`。
- `set_tid_address(addr)`：锁任务表取当前进程，写 `clear_child_tid = addr`，返回 `Ok(proc.pid as isize)`；无任务/当前进程 `EINVAL`。
- `current_pid_value`：返回 `state.current`（任务表未初始化 `None`；即使 `procs` 无该 pid 仍返回 `current`）。
- `process_snapshot`：复制每个进程 `ProcInfo { pid, ppid, state, comm }`；状态字符：`Runnable → 'R'`，`WaitingChild | WaitingPipe | Sleeping | WaitingFutex | WaitingPoll | WaitingSignal → 'S'`，`Zombie → 'Z'`；按 `BTreeMap` pid 升序。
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
    envp: &[String],
) -> SyscallResult;
```

- `flags & CLONE_REPLACE != 0`：要求 `path` 为 `Some` 否则 `EINVAL`，调用私有 `execve_current(path, argv, envp)`（替换当前进程镜像）。
- 否则调用私有 `clone_process(flags, new_sp, parent_tid, child_tid, tls)`：
  - 锁 `TASK_MANAGER` 取 `state`（失败 `EINVAL`）；`child_pid = state.next_pid`；当前进程 `parent`、`parent_ctx = parent.ctx`、`parent_space = parent.space`（缺失 `EINVAL`）。
  - `child_space = if flags & CLONE_VM != 0 { parent_space.share() } else { parent_space.fork().ok_or(ENOMEM)? }`。
  - `child_ctx = parent_ctx.fork_child(new_sp)`（`a0` 清零；`new_sp` 为 `Some` 时替换子 `sp`）；若 `CLONE_SETTLS` 且 `tls` 设置则 `child_ctx.set_tls(tls)`。
  - `CLONE_PARENT_SETTID` 且 `parent_tid != 0`：向 `parent_space.write_user(parent_tid, &(child_pid as i32).to_le_bytes())`（错误忽略）。
  - `CLONE_CHILD_SETTID` 且 `child_tid != 0`：向 `child_space.write_user(child_tid, &(child_pid as i32).to_le_bytes())`（错误忽略）。
  - `state.next_pid += 1`；构造子 `Process`：`pid=child_pid`、`tgid= if CLONE_THREAD { parent.tgid } else { child_pid }`、`ppid=parent.pid`、`state=Runnable`、`space=Some(child_space)`、`ctx=Some(child_ctx)`、克隆 `cwd`/`comm`/`exe_path`；`fds = if flags & CLONE_FILES != 0 { parent.fds.share() } else { parent.fds.fork_clone() }`、`wait_pid=0`、`wait_addr=default`、`pending_pipe=None`、`sleep_until_ms=0`、futex 字段 0、`poll_active=false`、`poll_deadline_ms=0`、`sigwait_set=0`、`sigwait_info=default`、`sigwait_deadline_ms=0`、`sig_actions=parent.sig_actions`、`sig_mask=parent.sig_mask`、`sig_pending=0`、`sig_codes=[0;65]`、`sig_pids=[0;65]`、`altstack=parent.altstack`、`alarm_next_us=0`、`alarm_interval_us=0`、`clear_child_tid = if CLONE_CHILD_CLEARTID { child_tid } else { default }`、`resched=false`、`suppress_resched=false`、`jump_to_user=false`、`priority=parent.priority`、`in_queue=false`、`rlimits=parent.rlimits`、`robust_list=default`。
  - 插入子进程到 `procs`；`enqueue(child_pid)`；置父 `resched=true`；返回 `Ok(child_pid as isize)`。
  - 注意：`CLONE_THREAD` 当前仅共享 `tgid` 与（配合 `CLONE_VM`）地址空间；`CLONE_FILES` 共享同一 `FdTable`（`parent.fds.share()`），未置位时 `fork_clone()` 复制槽表但槽内 `FileObject` 共享 `FileDescription`/管道/网络 token；未实现 `CLONE_FS`/`CLONE_SIGHAND`/线程组退出等语义；`CLONE_PARENT_SETTID`/`CLONE_CHILD_SETTID` 写入失败被忽略；子进程初始 `exit_code=0`、`comm` 继承父 `comm`；子进程继承信号处置表、屏蔽字与 altstack，pending 清零、timer 不继承。
- 私有 `execve_current(path, argv, envp) -> SyscallResult`：
  1. 当前 `cwd`（无当前进程回退 `"/"`）；`canonical = normalize(&cwd, path)`；`load_path = resolve_exec_path(&canonical)`：私有 `resolve_exec_path` 对 `"/proc/self/exe"` 返回当前进程 `exe_path`，否则返回原路径；用于 BusyBox ash 在 `execve` 返回 `ENOEXEC` 时重执行 `/proc/self/exe`。
  2. `args: Vec<String> = argv.to_vec()`；`bytes = with_vfs(|vfs| vfs.read_file(&load_path)).flatten().ok_or(ENOENT)?`。
  3. Shebang 解析循环（`while bytes.starts_with(b"#!")`）：`depth >= 4` → `EINVAL`；取行到首个 `\n` 或 `\r`；`core::str::from_utf8(&bytes[2..line_end])` 失败 `EINVAL`；trim；按首个空白拆为 `interpreter` 与 `optional_arg`（非空才保留）；解释器为空 `EINVAL`；`interpreter_path = normalize("/", interpreter)`；构造新 `args`：`[interpreter_path, optional_arg?, load_path, args[1..]]`（若原 `args.len()>1` 追加除 argv[0] 外其余）；`load_path = resolve_exec_path(&interpreter_path)`；重新读文件（失败 `ENOENT`）。
  4. `load_elf(&bytes, &mut read_file)`（`read_file` 闭包经 `with_vfs` 读取任意路径）：`Some(loaded)` 继续；`None` 且 `is_elf(&bytes)` 为真返回 `EINVAL`；`None` 且非 ELF 返回 `ENOEXEC`。
  5. `fallback = load_path.rsplit('/').next().unwrap_or(&load_path)`；若 `args` 为空则 `setup_user_stack(&mut loaded, &[fallback], &env_refs)`，否则以 `args.iter().map(String::as_str).collect()` 与 `envp.iter().map(String::as_str).collect()` 作为 argv/envp（`envp` 为空时栈上提供默认 `PATH=/sbin:/usr/sbin:/bin:/usr/bin`）；失败 `ENOMEM`。
  6. 锁定 `TASK_MANAGER`：取当前进程 `proc` 与旧 `ctx = proc.ctx.ok_or(EINVAL)?`；构造新 `ctx = old_ctx; ctx.reset_user(loaded.entry, sp)`；将 `proc.space` 替换为 `Some(SharedSpace::new(loaded.space, loaded.brk_start))`（旧 `space` 移出后在新空间激活后释放）；激活新空间；`proc.ctx=Some(ctx)`；`proc.jump_to_user=true`；`proc.sig_actions=[SigAction::default();65]`、`proc.sig_pending=0`、`proc.sig_codes=[0;65]`、`proc.sig_pids=[0;65]`、`proc.robust_list=default`、`proc.sigwait_set=0`、`proc.sigwait_info=default`、`proc.sigwait_deadline_ms=0`、`proc.altstack=SignalAltStack::default()`、`proc.poll_active=false`、`proc.poll_deadline_ms=0`；`proc.exe_path=load_path.clone()`；`proc.comm` 取 `args.first().cloned().unwrap_or_else(|| load_path.clone())` 的最后 `/` 段（无则 `"process"`）；对 `proc.fds.take_cloexec()` 取出的每个对象记录 `CloseEvents`，释放任务锁后调用 `closed.wake()` 关闭带 `FD_CLOEXEC` 的 fd；返回 `Ok(0)`。注意 `sig_mask` 与 `rlimits` 不被 `execve` 清空；失败发生在锁之前时旧进程地址空间不被修改；进程保留原 fd 表（除 cloexec 项）、cwd、`sig_mask` 等字段。

## 进程退出、等待与信号

```rust
pub fn wait4_current(pid: i32, status_addr: UserAddr, options: i32) -> SyscallResult;
pub fn exit_current(code: i32) -> SyscallResult;
pub fn kill_pid(pid: i32, sig: i32, code: i32) -> SyscallResult;
pub fn sigtimedwait_current(set: u64, info: UserAddr, timeout_ms: Option<u64>) -> SyscallResult;
pub fn sigsuspend_current(mask: u64) -> SyscallResult;
pub fn set_robust_list(head: UserAddr, len: usize) -> SyscallResult;
pub fn get_robust_list(pid: i32, head_ptr: UserAddr, len_ptr: UserAddr) -> SyscallResult;
pub fn prlimit_current(
    pid: i32,
    resource: usize,
    new: Option<(u64, u64)>,
) -> Result<(u64, u64), Errno>;
```

- `wait4_current`：锁 `TASK_MANAGER`（未初始化 `ECHILD`）；遍历 `procs` 查找 `ppid == current && (pid <= 0 || pid == index as i32)` 的子进程，记录 `has_child` 与首个 `Zombie`。
  - 找到僵尸子进程：取 `exit_code`，构造 `exit_code` 的 4 字节 LE（普通退出为 `(code & 0xff) << 8`，信号终止为 `sig & 0x7f`）；若 `status_addr != 0`，取当前进程 `space`（缺失 `EFAULT`）调用 `write_user(status_addr, &status)`，失败 `EFAULT`；从 `procs` 移除子进程；返回 `Ok(child_pid as isize)`。
  - 无子进程：`ECHILD`。
  - 有子进程但无僵尸且 `options & 1 != 0`（`WNOHANG`）：`Ok(0)` 不阻塞。
  - 否则置当前进程 `state=WaitingChild`、`wait_pid=pid`、`wait_addr=status_addr`，返回 `Ok(0)`（随后 `finish_syscall` 因非 Runnable 切换走；信号会打断为 `EINTR`）。
  - `pid <= 0` 等待任意子进程；`pid > 0` 只匹配指定子进程。
- `exit_current(code)`：锁任务表；当前进程：`is_thread = tgid != pid`；若 `clear_child_tid != 0` 收集 `(space.share(), clear_child_tid)` 并清该字段；若 `robust_list != 0` 收集 `(space.share(), robust_list)` 并调用 `wake_robust_list` 生成待唤醒 futex 列表后清该字段；置 `state=Zombie`、`exit_code = (code & 0xff) << 8`、`in_queue=false`、`pending_pipe=None`；`shared = shares_fd_table(state, current)`（存在其他非 `Zombie` 且 `fds.same` 的进程）；仅当 `!shared` 时 `for object in proc.fds.drain() { closed.record(&object); }`；记录 `parent_pid = ppid`；取出的 `space` 在当前进程退出时放入 `state.deferred_space`（替换的旧空间在任务锁外释放），非当前进程直接释放。
  - 若 `parent_pid != 0 && !is_thread`：若父进程为 `WaitingChild` 且 `(wait_pid == -1 || wait_pid == current as i32)`：写 `wait_status(code)` 到父 `wait_addr`（若非 0，失败忽略）；设置父 `ctx` 返回 `current as isize`；父 `state=Runnable`、清 `wait_pid=0`、`wait_addr=default`、`woke_parent=true`；若 `woke_parent` 则从 `procs` 移除当前进程并 `enqueue(parent_pid)`；随后调用私有 `notify_parent_sigchld(state, parent_pid)`：若父进程 `sig_actions[SIGCHLD].handler` 既非 `SIG_DFL` 也非 `SIG_IGN`，则置父 `sig_pending |= sig_bit(SIGCHLD)`，若未被屏蔽且 `interrupt_blocked_proc(parent)` 成功则入队父进程。
  - 释放锁后：`closed.wake()` 唤醒管道读者/写者、清理无写者的 net socket 并调用 `net::wake_net()`；对每个 robust futex 地址调用 `futex_wake_addr(addr, 1)`；若存在 `clear_child_tid`：向该地址写 4 字节 `0i32`（经对应 `space.write_user`，失败忽略）并 `futex_wake_addr(addr, usize::MAX)`。
  - 若 `is_thread`：重新锁任务表从 `procs` 移除当前 pid。返回 `Ok(0)`。非线程且父进程未等待时保持 `Zombie` 供 `wait4` 回收；无父进程（`ppid==0`）也保留僵尸项，调度器无就绪任务时可能以 `exit(0)` 结束。
- `sigsuspend_current(mask)`：锁任务表取当前进程；保存旧 `sig_mask` 到 `sigsuspend_saved`，置 `sig_mask = mask & !(SIGKILL|SIGSTOP)`、`sigsuspend_active = true`；若已有可投递信号（`sig_pending & !new_mask != 0` 或 `SIGKILL` pending）返回 `EINTR`；否则置 `state=WaitingFutex`、`futex_addr = usize::MAX`、`futex_deadline_ms=0` 并返回 `Ok(0)`；信号投递时恢复保存的屏蔽字。
- `kill_pid(pid, sig, code)`：信号范围校验 `(0..=64).contains(&sig)`，否则 `EINVAL`；锁任务表（未初始化 `ESRCH`）：
  - `pid == 0`：目标为当前进程；`pid > 0`：目标为 `pid as usize`；`pid == -1`：对除当前进程外所有非 `Zombie` 进程调用 `kill_pid_locked` 并以 `closed.append` 合并 `CloseEvents`，释放锁后调用 `closed.wake()`，返回 `Ok(0)`（注意该分支未在调用前检查 `sig == 0`，但 `kill_pid_locked` 对 `sig == 0` 直接返回空事件）；`pid < -1`：`ESRCH`。
  - 其他目标不在 `procs` → `ESRCH`；目标存在且 `sig == 0` → `Ok(0)`（仅存在性探测，不改变状态）。
  - 其余 `kill_pid_locked(state,target,sig,code)` 后释放锁，按返回的 `CloseEvents` 调用 `wake`（管道/net 等待者），返回 `Ok(0)`。
- 私有 `kill_pid_locked(state,pid,sig,code) -> CloseEvents`：
    - `sig == 0` 或目标不存在/`Zombie`：返回空。
    - `action = proc.sig_actions[sig]`；`ignore = action.handler == SIG_IGN || (action.handler == SIG_DFL && default_ignored(sig))`。
    - 若 `sig == SIGKILL` 或（`action.handler == SIG_DFL && !default_ignored(sig)`）：调用 `force_kill_locked(state,pid,sig)`（对线程组所有成员生效）。
    - 若 `ignore`：若 `handler == SIG_IGN` 清除 pending 中该信号位；返回空。
    - 否则置 `proc.sig_pending |= sig_bit(sig)`、记录 `proc.sig_codes[sig] = code` 与发送方 `proc.sig_pids[sig] = sender`（发送方为当前进程 `tgid`；无当前进程为 0）；若 `complete_sigwait_locked(proc)` 完成正在等待的 `rt_sigtimedwait` 则返回；否则若该信号未被 `sig_mask` 屏蔽且进程当前非 `Runnable`，调用 `interrupt_blocked_proc(proc)`，成功则 `enqueue(pid)`（使其返回 `EINTR`）。
  - 私有 `force_kill_locked(state,pid,sig) -> CloseEvents`（非信号处理终止路径）：目标不存在/`Zombie` 返回空；取目标 `tgid`，收集 `tgid` 相同且非 `Zombie` 的所有线程组进程（排序时组领导者优先），逐个调用 `force_kill_one_locked` 并合并事件；即致命信号/`SIGKILL` 终止整个线程组。
  - 私有 `force_kill_one_locked(state,pid,sig) -> CloseEvents`：`shared = shares_fd_table(state,pid)`；`is_thread = tgid != pid`；置 `state=Zombie`、`exit_code = sig & 0x7f`、`in_queue=false`、`pending_pipe=None`；仅当 `!shared` 时对 `proc.fds.drain()` 的每个对象 `closed.record(&object)`；取出的 `space` 若为当前 pid 放入 `state.deferred_space`（替换的旧值立即释放），否则直接释放；若为线程立即从 `procs` 移除并返回 `closed`；非线程时若父进程 `WaitingChild` 且匹配 `wait_pid`：写 `wait_status`、设置父 `ctx` 返回 `pid`、父 `Runnable`、清等待字段并移除当前 pid、入队父；无论父是否等待均调用 `notify_parent_sigchld(state, parent_pid)`；返回 `closed`。
  - 信号当前无排队队列（每信号仅 1 pending 位）；无 `SA_RESTART`/自动重启、无 `sigaltstack` 系统调用、无停止/继续作业控制（`SIGSTOP` 默认动作按 `force_kill_locked` 处理，`SIGKILL` 强制）；`sig_mask` 与 pending 合并为 64 位（信号 1..=64）。
- `sigtimedwait_current(set, info, timeout_ms)`：锁任务表取当前进程；`set &= !(sig_bit(SIGKILL) | sig_bit(SIGSTOP))`；若 `sig_pending & set != 0`，取最低信号号 `signo`，清除该 pending 位，读取 `sig_codes[signo]`/`sig_pids[signo]` 并通过 `write_siginfo(space, info, signo, code, pid)` 向 `info` 写 128 字节（`info == 0` 直接成功）：偏移 0 `signo`、8 `code`、16 `pid`，其余零；成功返回 `signo`，写失败返回 `EFAULT`；否则若 `timeout_ms == Some(0)` 返回 `EAGAIN`；否则置 `state=WaitingSignal`、`sigwait_set=set`、`sigwait_info=info`、`sigwait_deadline_ms = timeout_ms.map(|ms| now_ms + ms).unwrap_or(0)`，返回 `Ok(0)`。`complete_sigwait_locked` 在信号到达或到期前完成等待并写回 `siginfo_t`；超时由 `expire_timers_locked` 返回 `EAGAIN`；其他可投递信号打断返回 `EINTR`。
- `set_robust_list(head, len)`：`len != ROBUST_LIST_HEAD_SIZE`（24）返回 `EINVAL`；`with_current_process(|proc| proc.robust_list = head)`，无当前进程 `EINVAL`，返回 `Ok(0)`。
- `get_robust_list(pid, head_ptr, len_ptr)`：`pid` 非 0 且不等于当前 pid 返回 `ESRCH`；`head_ptr`/`len_ptr` 为 0 或用户写失败返回 `EFAULT`；向用户写当前 `robust_list` 地址与 `ROBUST_LIST_HEAD_SIZE`（24），返回 `Ok(0)`。
- `prlimit_current(pid, resource, new)`：`resource >= RLIMIT_COUNT` → `EINVAL`；锁任务表，`pid != 0 && pid != current as i32` 返回 `ESRCH`；取当前进程 `proc.rlimits[resource]` 为旧值；若 `new = Some((cur, max))` 且 `cur > max` 返回 `EINVAL`，否则写入新值；返回旧 `(cur, max)`。默认表见 `default_rlimits()`。
- 私有 `handle_robust_futex(space, addr, tid, wakes)`：读取用户地址 4 字节 `u32`；若低 30 位 `FUTEX_TID_MASK` 不等于退出线程 `tid` 或已置 `FUTEX_OWNER_DIED` 则返回；否则通过用户写操作置位 `FUTEX_OWNER_DIED` 并保留 `FUTEX_WAITERS`；若原值含 `FUTEX_WAITERS` 则把 `addr` 加入 `wakes`。
- 私有 `wake_robust_list(space, head, tid, wakes)`：读取 `robust_list_head` 24 字节（`entry: u64`、`futex_offset: i64`、`pending: u64`）；从 `entry` 沿链表（最多 `ROBUST_LIST_LIMIT = 128` 项，遇到 `head`、无效读或自环停止）对每个节点项计算 `entry + futex_offset` 调用 `handle_robust_futex`；若 `pending != 0` 再处理 `pending as i64 + futex_offset` 的 futex。退出路径在释放任务锁后对 `wakes` 中每个地址调用 `futex_wake_addr(addr, 1)`。

## 管道、socketpair 等待与唤醒

```rust
pub fn has_pipe_writer(id: usize) -> bool;
pub fn wait_pipe_read(id: usize, addr: UserAddr, len: usize) -> bool;
pub fn has_pipe_reader(id: usize) -> bool;
pub fn wait_pipe_write(id: usize) -> bool;
pub fn wake_net_waiters();
pub fn wake_pipe_writers(id: usize);
pub fn wake_pipe_readers(id: usize);
```

- `has_pipe_writer(id)`：锁任务表，扫描非 `Zombie` 进程的 `proc.fds.has_writer(id)`：匹配 `FileObject::PipeWrite(id)`、`SocketPair { write_id == id }` 或 `Socket(token == id)` 即真。`has_pipe_reader(id)` 扫描 `proc.fds.has_reader(id)`：匹配 `PipeRead(id)` 或 `SocketPair { read_id == id }`（`Socket(token)` 不匹配 reader）。
- `wait_pipe_read(id, addr, len) -> bool`：先检查 `has_pipe_writer(id)`，无写端返回 `false`（不改状态）；锁任务表，取当前进程，置 `state=WaitingPipe`、`pending_pipe=Some(PipeWait{id,addr,len,write:false})`；返回 `true`。
- `wait_pipe_write(id) -> bool`：先检查 `has_pipe_reader(id)`，无读端返回 `false`（调用者据此返回 `EPIPE`）；锁任务表，取当前进程，置 `state=WaitingPipe`、`pending_pipe=Some(PipeWait{id,addr:default(),len:0,write:true})`；若存在保存的 `ctx`，调用 `ctx.rewind_sepc(4)`（使系统调用在唤醒后重新执行）；返回 `true`。
- 私有 `wake_pipe_writers_inner(id)`：在单次任务表锁内查找首个 `state==WaitingPipe` 且 `pending_pipe.write && pending_pipe.id == id` 的进程，置该进程 `state=Runnable`、`pending_pipe=None`、`enqueue`；不写返回值（写 syscall 已在 `wait_pipe_write` 时回退 sepc，由重试完成）。
- 私有 `wake_pipe_readers_inner(id)`：循环处理：锁任务表查找首个 `state==WaitingPipe` 且 `pending_pipe.write == false && pending_pipe.id == id` 的进程，记录 `(pid, addr, len)`；无则返回；释放锁，`count = min(len, 4096)`；`count <= 256` 使用栈缓冲，否则使用 `vec![0;count]`；`with_vfs(|vfs| vfs.pipe_read(id,&mut buf))` 失败 → 返回；`eof = data.is_empty() && !has_pipe_writer(id)`；若 `data.is_empty() && !eof` → 返回；由 `finish_pipe_reader` 锁任务表取 `procs[pid]`（缺失返回）：若 `!eof`，使用 `proc.space.write_user(addr, data)` 写入并设置 `proc.ctx` 返回 `data.len()`（写成功）或 `EFAULT.as_isize()`（失败）；若 `eof`，设置 `ctx` 返回 0；置 `state=Runnable`、`pending_pipe=None`、`enqueue(pid)`；释放锁；若 `!data.is_empty()` 调 `wake_pipe_writers_inner(id)`（腾出管道空间）；继续循环唤醒下一个读者。
- 公开 `wake_pipe_writers(id)`/`wake_pipe_readers(id)` 分别执行对应的 `_inner` 后调用私有 `notify_pipe_event()`：`notify_pipe_event()` 调用 `crate::net::wake_net()`，由 `wake_net()` 经 `wake_net_waiters()` 在一次任务表锁内依次唤醒 `WaitingFutex + WAKE_ID` 与全部 `WaitingPoll` 进程并入队（前者清 futex 字段并设 `wake_grace=4`，后者只转 `Runnable`；不分配全量 pid 列表）。因此关闭管道端点/读写管道也会使 `ppoll`/`pselect6` 等待者重新检查就绪。`wake_net_waiters()` 为公开函数；无任务管理器时直接返回；不修改 `ctx`。
- 等待者被唤醒后的 `ctx` 已保存返回值和原 sepc（读 syscall 已推进 4 字节；`read_wait` 写等待通过 `wait_pipe_write` 回退 4 字节后重跑）；由调度器恢复。

## 定时睡眠、futex 与 poll 等待状态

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
pub fn block_retry_until(deadline_ms: u64) -> SyscallResult;
pub fn yield_current() -> SyscallResult;

pub fn poll_wait_active() -> bool;
pub fn poll_wait_deadline_ms() -> u64;
pub fn begin_poll_wait(deadline_ms: u64);
pub fn clear_poll_wait();
pub fn block_waiting_poll() -> bool;
```

- `sleep_current(ms)`：`ms == 0` 直接返回；`wake_at = current_time_ms().saturating_add(ms)`；锁任务表取当前进程，置 `state=Sleeping`、`sleep_until_ms=wake_at`，若有 `ctx` 设返回 0。`rearm_timer` 将睡眠截止时间（毫秒换算微秒）纳入 supervisor timer；定时中断到期将进程置 `Runnable` 并入队；若在睡眠中被信号打断则 `interrupt_blocked_proc` 设 `EINTR`。不写用户 `nanosleep` 剩余时间。
- `futex_wait(addr, expected, timeout_ms)`：当前进程读取用户地址 `addr` 的 4 字节 LE `u32`（`space.read_user`；无当前进程/无 `space`/读取失败统一 `EFAULT`）；值不等于 `expected` 返回 `EAGAIN`；`timeout_ms == Some(0)` 返回 `ETIMEDOUT`；`deadline = timeout_ms.map(|ms| current_time_ms().saturating_add(ms)).unwrap_or(0)`；锁任务表取当前进程，置 `state=WaitingFutex`、`futex_addr=addr.as_usize()`、`futex_deadline_ms=deadline`，设 `ctx` 返回 0；返回 `Ok(0)`。超时由 `expire_timers_locked` 在 deadline 到达时设 `ETIMEDOUT`；被信号打断时 `interrupt_blocked_proc` 设 `EINTR`。
- 私有 `futex_wake_addr(addr: usize, count: usize) -> SyscallResult`：锁任务表，取所有 `state==WaitingFutex && futex_addr==addr` 的 pid（`BTreeMap` 遍历顺序），`take(count)`；对每个：记录 `net_wait = proc.futex_addr == crate::net::WAKE_ID`；置 `Runnable`、清 `futex_addr=0`、`futex_deadline_ms=0`；仅当 `!net_wait` 时设 `ctx` 返回 0（网络等待者通过回退 sepc 重跑 syscall，不覆盖返回值）；`enqueue`；返回 `Ok(woken as isize)`。`futex_wake(addr,count)` 转发。
- `futex_requeue(addr, new_addr, wake_count, requeue_count)`：锁任务表，取所有 `state==WaitingFutex && futex_addr==addr` 的 pid 列表；`wake_n = min(wake_count, len)`，对前 `wake_n` 个置 `Runnable`、清 futex 字段、ctx 返回 0、`enqueue`；剩余列表取 `mute_n = min(requeue_count, remaining)`，对前 `mute_n` 个仅更新 `futex_addr = new_addr`（保持 `WaitingFutex` 与原 deadline）；返回 `Ok((wake_n + mute_n) as isize)`。不比较用户内存（`FUTEX_CMP_REQUEUE` 的期望值比较未实现）。
- `block_retry_until(deadline_ms)`：若 `current_pid_value().is_none()` 返回 `EINVAL`；`with_current_process` 将当前进程置 `state=WaitingFutex`、`futex_addr=crate::net::WAKE_ID`、`futex_deadline_ms=deadline_ms`，若保存 `ctx` 则 `ctx.rewind_sepc(4)`（唤醒后重新执行 syscall）；返回 `Ok(0)`；`deadline_ms == 0` 表示无超时。被 `net::api::block_retry`、`fs::api::pselect6_impl` 调用；由 `wake_net`/`futex_wake` 或 timer 唤醒。
- `yield_current()`：请求当前进程重调度（`request_resched()` 置 `resched = true`）；返回 `Ok(0)`（无当前进程也返回 `Ok(0)`）。`request_resched()` 与 `suppress_resched()` 为公开辅助：前者置 `resched`，后者置 `suppress_resched`（控制台写完成后抑制本系统调用返回处的切换，并在 `finish_syscall` 中清除两个标志）。
- `poll_wait_active()`：当前进程 `poll_active`（无当前进程 `false`）；`poll_wait_deadline_ms()`：当前进程 `poll_deadline_ms`（`0` 表示无限等；无当前进程 `0`）；`begin_poll_wait(deadline_ms)`：设置当前进程 `poll_active=true`、`poll_deadline_ms=deadline_ms`；`clear_poll_wait()`：清 `poll_active=false`、`poll_deadline_ms=0`。
- `block_waiting_poll()`：锁任务表取当前进程，置 `state=WaitingPoll`，若存在 `ctx` 调 `ctx.rewind_sepc(4)`（使 `ppoll` 唤醒后重新执行）；成功返回 `true`，无任务/当前进程返回 `false`。`ppoll` 与 `pselect6` 共用 `poll_active`/`poll_deadline_ms`；`ppoll` 使用 `WaitingPoll`（可被 `notify_pipe_event` 的 `wake_net_waiters` 或 timer 唤醒），`pselect6` 使用 `block_retry_until` 的 `WaitingFutex + WAKE_ID`（由 `wake_net`/pipe event 调用 `net::wake_net` 或 timer 唤醒）。

## 信号与间隔定时器接口

```rust
pub fn set_sigaction(signo: i32, action: Option<SigAction>) -> Result<SigAction, Errno>;
pub fn set_sigprocmask(how: usize, set: Option<u64>) -> Result<u64, Errno>;
pub fn sigreturn_current() -> SyscallResult;
pub fn set_real_timer(which: i32, new: Option<(u64, u64)>) -> Result<(u64, u64), Errno>;
pub fn get_real_timer(which: i32) -> Result<(u64, u64), Errno>;
```

- `set_sigaction(signo, action)`：`signo` 必须在 `1..=64` 否则 `EINVAL`；锁任务表取当前进程（无任务/进程 `EINVAL`）；若 `action=Some(act)`：对 `SIGKILL`/`SIGSTOP`，若 `handler != SIG_DFL || flags != 0 || mask != 0` 返回 `EINVAL`；保存 `SigAction` 到当前线程组（`tgid` 相同）的所有进程；若 `handler == SIG_IGN` 则清除该信号在各进程中的 `sig_pending` 位；返回当前进程旧 `SigAction`（`action=None` 仅查询）。`SA_ONSTACK`/`SA_NODEFER` 被投递逻辑识别，其他 flags 保存但不处理。
- `set_sigprocmask(how, set)`：`how > 2` → `EINVAL`；锁任务表取当前进程；`old = sig_mask`；若 `set=Some(bits)`：`how 0` 为 `old | bits`、`1` 为 `old & !bits`、`2` 为 `bits`；清除 `SIGKILL`/`SIGSTOP` 位；写回；返回旧 mask。无任务/进程 `EINVAL`。
- `sigreturn_current()`：若 `RT_SIGFRAME_SIZE == 0` 返回 `EINVAL`；锁任务表取当前进程 `space.share()` 与 `ctx`（缺失 `EINVAL`）；从用户 `ctx.sp()` 读取 `RT_SIGFRAME_SIZE` 字节（`space.read_user`）；调用 HAL `decode_rt_sigframe(&bytes, &mut frame)`；解码失败：释放锁调用 `exit_current(139)`，返回 `Ok(0)`；成功：设 `proc.sig_mask = saved.mask & !(SIGKILL|SIGSTOP)`、`proc.altstack = saved.altstack`、`proc.ctx = Some(frame)`、`proc.jump_to_user = true`，返回 `Ok(0)`。`decode_rt_sigframe` 的布局/扩展状态校验由 `ostd::hal` 文档定义；不恢复 pending/timer。
- `set_real_timer(which, new)`：仅 `which == 0`（`ITIMER_REAL`），否则 `EINVAL`；锁任务表取当前进程（无则 `EINVAL`）；`now = current_time_us()`；`old_interval = alarm_interval_us`、`old_remaining = if alarm_next_us !=0 { alarm_next_us.saturating_sub(now) } else { 0 }`；若 `new=Some((interval_us, value_us))`：设 `alarm_interval_us=interval_us`，`alarm_next_us= if value_us !=0 { now + value_us } else { 0 }`；返回 `Ok((old_interval, old_remaining))`。
- `get_real_timer(which)`：仅 `which == 0` 否则 `EINVAL`；`with_current_process` 读取 `alarm_interval_us`，`remaining = alarm_next_us !=0 ? alarm_next_us.saturating_sub(current_time_us()) : 0`；返回 `(interval_us, remaining_us)`，无当前进程 `EINVAL`。
- 说明：`alarm_next_us` 到期时由 `expire_timers_locked` 置 `SIGALRM` pending；`alarm_interval_us != 0` 时按 `alarm_next_us + interval`（落后则 `now+interval`）重装，否则清零（一次性）。间隔计时器归当前进程，`fork` 不继承（子初始 0），`execve` 不清除 `alarm_next_us`/`alarm_interval_us`（当前源码未在 exec 重置）；`SIGALRM` 默认动作按 `default_ignored` 为假，从而默认终止进程。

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
- `mmap_current(addr,len,prot,flags,fd,offset)`：锁定任务表取当前进程 `space.share()` 与 `file_desc: Option<Arc<FileDescription>>`：`flags & MAP_ANONYMOUS != 0` 为 `None`；否则 `fd < 0` 返回 `EBADF`；`proc.fds.get(fd as usize)` 仅接受 `Some(FileObject::File(desc))`，其他返回 `EBADF`；释放任务锁。随后在锁外：`file_data = match file_desc { Some(desc) => Some(desc.mmap_data()?), None => None }`（`mmap_data` 对路径文件使用 VFS `read_file`，缺失返回 `ENOENT`；对脱链描述返回共享保留数据拷贝）；调用 `space.mmap(addr,len,prot,flags,file_data.as_deref(),offset)`。无任务状态/当前进程项/无当前进程返回 `EINVAL`；当前进程无 `space` 返回 `EFAULT`。
- `munmap_current(addr,len)`：`with_current_process(|proc| { let space = proc.space.as_ref().ok_or(EFAULT)?; space.munmap(addr,len) }).ok_or(EINVAL)?`；无当前进程 `EINVAL`；当前进程无 `space` `EFAULT`。
- `mprotect_current(addr,len,prot)`：`perm = UserPerm::from_bits_truncate(prot as u8)`；`with_current_process(|proc| { let space = proc.space.as_ref().ok_or(EFAULT)?; space.mprotect(addr,len,perm) }).ok_or(EINVAL)?`；无当前进程 `EINVAL`；当前进程无 `space` `EFAULT`。

## SysV 共享内存系统调用与段表

```rust
pub fn shmget(key: i32, size: usize, flags: usize) -> SyscallResult;
pub fn shmctl(shmid: i32, cmd: usize) -> SyscallResult;
pub fn shmat(shmid: i32, shmaddr: UserAddr, flags: usize) -> SyscallResult;
pub fn shmdt(addr: UserAddr) -> SyscallResult;
```

- `shmget(key, size, flags)`：`size` 经 `checked_add(PAGE_SIZE-1)` 后向下页对齐到 `PAGE_SIZE` 的倍数（溢出 `EINVAL`）；对齐后为 0 返回 `EINVAL`，超过 `MAX_SINGLE_ALLOC_BYTES` 返回 `ENOMEM`。锁 `SHM_TABLE`：`key != 0` 时按 `key` 查找已有段，找到且 `segment.size >= size` 直接返回其 id（即使未置 `IPC_CREAT`），`segment.size < size` 返回 `EINVAL`；未找到且 `flags & SHM_IPC_CREAT == 0` 返回 `ENOENT`。`key == 0` 总是新建段（不查找）。新建时 `pages = size / PAGE_SIZE`，`try_reserve(pages)` 预留帧向量并逐页 `FrameTracker::alloc_zeroed(1)` 急切分配零页帧，任一失败返回 `ENOMEM`（已分配帧随局部向量释放）；id 取 `next_id` 后以 `wrapping_add(1).max(1)` 递增（初值 1），插入 `segments` 并返回 id。仅检查 `SHM_IPC_CREAT`，忽略 `IPC_EXCL` 与权限位。
- `shmat(shmid, shmaddr, flags)`：锁 `SHM_TABLE` 按 `shmid` 查找段，不存在返回 `EINVAL`，克隆 `Vec<Arc<FrameTracker>>` 后释放段表锁。`flags & SHM_RDONLY != 0` 时权限为 `UserPerm::READ`，否则 `READ | WRITE`（其他标志忽略）。取当前进程 `SharedSpace`（缺失返回 `EFAULT`），调用 `attach_shared` 以 `map_shared_frame` 急切映射全部页帧并登记 `LazyVma`/`shm_regions`，返回挂接起始地址；挂接失败按 `attach_shared` 规则返回 `EINVAL`/`ENOMEM` 并回滚已映射页。
- `shmdt(addr)`：取当前进程 `SharedSpace`（缺失返回 `EINVAL`），调用 `detach_shared(addr)`：仅接受 4 KiB 对齐且精确等于某次挂接起点的地址（否则 `EINVAL`），解除本进程该挂接的页表映射、驻留记录与 VMA 范围并返回 `Ok(0)`；不删除 `SHM_TABLE` 中的段，也不影响其他进程/线程的挂接。
- `shmctl(shmid, cmd)`：仅接受 `cmd == SHM_IPC_RMID`（0），否则 `EINVAL`。锁 `SHM_TABLE` 从 `segments` 移除该 id：存在返回 `Ok(0)`，不存在返回 `EINVAL`。移除段后新 `shmat` 返回 `EINVAL`，但已有挂接因页表 `PteMeta` 持有 `Arc<FrameTracker>` 而继续有效，直到对应挂接解除或地址空间释放；段表没有 attach 计数，最后解除挂接不会自动删除段（仅 `IPC_RMID` 删除）。
- 限制：仅实现上述最小 SysV 共享内存接口；不支持 `IPC_STAT`/`IPC_SET`/`IPC_INFO`、无权限/uid/gid/mode 检查、无 `IPC_EXCL` 语义、无 attach 计数与自动销毁、无段表容量或段数上限（单段大小受 `MAX_SINGLE_ALLOC_BYTES`（固定 20 MiB）约束）；`shmget` 新建时急切分配全部零页帧，`shmat` 时急切建立 PTE（不走需求分页）；进程退出随地址空间释放解除映射，段仍保留在全局段表直至 `IPC_RMID`；`fork` 后子进程复制 `shm_regions` 并与父进程共享同一物理帧（真正共享、非 COW）。
- 与 `mmap`/`munmap`：挂接范围同时登记在 `vmas` 与 `shm_regions`，因此 `mmap` 分配/非 `MAP_FIXED` 重叠检查与 `shmat` 重叠检查共享 VMA 集合；`munmap`/`MAP_FIXED` 经 `unmap_range` 解除相交的共享映射页但不移除 `shm_regions` 登记，完整解除应使用 `shmdt`。

## 锁与所有权不变量汇总

- 进程状态与 fd 槽表通过 `TASK_MANAGER` 互斥锁访问（`with_current_process` 内访问 `proc.fds` 时形成 `TASK_MANAGER -> FdTable.slots`）；`SharedSpace` 的 `mm` 与 `space` 互斥锁按 `mm -> space` 获取，且持有 `space` 时调用 `AddressSpace::with_user_*` 会在闭包期间额外持有 `ostd` 页帧锁。定时器中断路径 `handle_timer_interrupt`/`finish_syscall` 在释放 `TASK_MANAGER` 锁后调用 `CloseEvents::wake`、`busy_wait_ms` 与 `rearm_timer`（`rearm_timer` 自己短暂加锁读取最早截止）。
- `SharedSpace` 以 `Arc` 在 `Process.space`、本地临时 `share()` 变量间共享；`fork` 生成独立 `AddressSpace` 与克隆的 `MmState`（含 `shm_regions`，共享映射帧在父子间保持真正共享，其余页 COW）；`CLONE_VM` 线程共享同一 `SharedSpace` 及 `MmState`。
- `SHM_TABLE` 互斥锁独立于 `TASK_MANAGER`、`SharedSpace.mm`/`space`：`shmget`/`shmctl` 仅持 `SHM_TABLE`；`shmat` 在 `SHM_TABLE` 锁内克隆帧 `Arc` 后立即释放锁，再进入 `SharedSpace::attach_shared`（锁顺序 `mm -> space`）；`shmdt` 不访问 `SHM_TABLE`；`map_shared_frame` 的共享 `Arc<FrameTracker>` 引用由 `PteMeta::frame` 持有，解除映射只减少引用。
- `Process.ctx` 保存最近一次 syscall/定时抢占时的完整 `TrapFrame`；阻塞路径通过修改 `ctx` 的寄存器返回值或回退 `sepc` 表达唤醒结果与 syscall 重试；信号投递通过修改当前 `frame` 并复制回 `proc.ctx` 保存处理函数现场；`finish_syscall`/`handle_timer_interrupt` 在切换时将其复制到 `*frame`。
- `Process.fds: FdTable` 的槽表由 `Arc<Mutex<Vec<Option<FdSlot>>>>` 承载（`FdSlot { object, cloexec }`）：`fork_clone()` 复制槽位（含 `cloexec`）并共享槽内 `FileObject`（`File`/`Dir` 共享 `FileDescription`，管道/网络 id/token 共享，`SocketPair` 共享 `flags` 原子标志）；`CLONE_FILES` 使用 `share()` 共享同一槽表；`FdTable::same` 以 `Arc::ptr_eq` 判断共享。`shares_fd_table(state,pid)` 扫描其他非 `Zombie` 进程是否存在同一 `FdTable`；`exit_current`/`force_kill_one_locked` 仅在无共享表时排空槽表并把旧对象记录到 `CloseEvents`，随后在任务锁外 `wake()`；共享表中仍有存活使用者时退出/被杀进程不关闭其槽。管道/网络端存活由 `has_pipe_writer`/`has_pipe_reader` 经 `FdTable::has_writer`/`has_reader` 全表扫描判定。fd 分配（`alloc_current`/`dup_current`/`fcntl_current`/`alloc_in`）按 `RLIMIT_NOFILE` 与 `MAX_FDS` 较小值限制；`execve` 调用 `take_cloexec()` 关闭 `FD_CLOEXEC` 槽并在锁外唤醒。
- 调度器可由 supervisor timer 中断抢占用户态（`handle_timer_interrupt`），也可由系统调用返回/阻塞路径切换；timer tick 只在当前 `Runnable` 进程有可投递 pending 信号时装载 5 ms 周期片，其余公平性由显式 `resched`（`sched_yield`/管道写）与 `has_other_runnable` 保证；控制台写经 `suppress_resched` 抑制单次切换；从 futex 唤醒的进程在 `wake_grace`（4 次系统调用）内延后自动公平重调度。SysV 共享内存仅实现最小子集（无 `IPC_STAT`/`IPC_SET`/`IPC_INFO`、无权限/uid/gid/mode 检查、无 attach 计数）。无 SMP、无内核抢占；`CLONE_FILES` 已实现（共享 `FdTable`），无 `CLONE_FS`/`CLONE_SIGHAND`、无信号排队、无 `sigaltstack` syscall、无作业停止/继续状态；`sig_pending` 为单 64 位位图（每信号仅记一次，`sig_codes`/`sig_pids` 各记录最近一次 `si_code`/`si_pid`）；`SIGCHLD` 由子进程退出通知（父进程显式设置非默认/非忽略处理器或 `rt_sigtimedwait` 等待）；`SIGALRM` 由 `ITIMER_REAL` 驱动；致命信号/`SIGKILL` 终止整个线程组。
