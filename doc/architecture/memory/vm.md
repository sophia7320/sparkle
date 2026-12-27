# COW、虚存系统调用与共享内存

[架构总览](../README.md) / [内存子系统](README.md) / COW 与虚存

## COW 与 `fork`

- `SharedSpace::fork()`（经 `AddressSpace::fork()` 与 `MmState` 克隆）创建独立页表与共享映射状态：
  - `AddressSpace::fork()` 通过 `fork_table`/`fork_leaf_table` 递归构建子页表结构，在叶页写锁内直接写入子 PTE/元数据，并在同一父叶页写锁周期内清除可写 PTE 的写位、置 `meta.cow=true`；遍历父页表用户映射时通过 `PteMeta` 取得 `FrameTracker` 共享引用并共享页面。
  - `shared=true` 的 SysV 共享映射在子表保持 `cow=false, shared=true` 与同一帧、原权限；父表不改动、不标记 COW。
  - 其余用户页在父子双方标记 `cow=true` 并清除硬件写位（riscv64 清除 PTE `W`，loongarch64 清除 PTE `D`）；只读页逻辑 `writable=false` 保持只读语义。
  - 克隆后的 `MmState` 复制 `shm_regions`；子进程可独立 `shmdt` 自己的挂接而不影响父进程。
  - `fork` 结束刷新 TLB。
- `resolve_cow(va)`：
  - 仅逻辑 `writable=true` 的页允许解析；非 COW 页若硬件可写直接成功。
  - 可写 COW 页分配新的零页、拷贝旧页内容、安装带原权限加 `WRITE` 的私有 PTE，并置 `cow=false, writable=true, dirty=true`，随后刷新 TLB。
  - 逻辑只读 COW 页返回失败，不因 COW 解析获得写权限。
- 用户写故障路径：`__sparkle_trap_rust` → `process::handle_page_fault` → 当前进程 `SharedSpace::handle_fault`（先尝试 `resolve_cow`，再尝试匿名延迟映射）。
- 用户写访问闭包在取页前自动解析 COW，不依赖故障路径才生效。

## `brk`

- `MmState` 维护线程共享、fork 克隆的 `brk_start` 与 `brk`。
- `brk(0)` 查询当前 `brk`。
- 增大 `brk`：
  - 增量超过 `MAX_SINGLE_ALLOC_BYTES`（固定 20 MiB）或新地址超过 `USER_VA_LIMIT` 时保持原 `brk`。
  - 否则从旧 `brk` 上取整到页到新 `brk` 上取整的每一页立即映射匿名读写页。
  - 任一页失败时通过 `unmap_mapped_pages` 回滚本次已映射前缀并保持原 `brk`。
- 缩小 `brk` 只更新 `brk` 标记，不解除已映射页。
- 低于 `brk_start` 的请求被钳制回当前 `brk`。

## `mmap` / `munmap` / `mprotect`

### `mmap`

- 要求 `len > 0`、地址页对齐（地址 0 时由内核分配）、`offset` 页对齐。
- `prot == 0` 或设置 `MAP_NORESERVE`（`0x4000`）视为保留映射；否则单次 `total > MAX_SINGLE_ALLOC_BYTES`（固定 20 MiB）返回 `ENOMEM`。
- 目标地址规则：
  1. `MAP_FIXED` 且 `addr != 0` 直接使用 `addr`。
  2. `addr != 0` 且非 `MAP_FIXED`，在其区间与现有 VMA/共享映射不重叠时使用 `addr`。
  3. `addr == 0`，或非 `MAP_FIXED` 与现有映射重叠时，经 `allocate_mmap_addr(mm, total)` 从 `mmap_next`（初始 `0x40000000`）页对齐扫描空隙并跳过内核 identity 区间。
- 最终要求 `end <= USER_VA_LIMIT` 且不与 `kernel_identity_range()` 相交，否则 `ENOMEM`；仅 `addr == 0` 时把 `mmap_next` 推进到 `max(mmap_next, end)`。
- `prot` 按位映射为 `UserPerm` 的 `READ`/`WRITE`/`EXEC`。
- `MAP_ANONYMOUS`（`0x20`）路径（忽略 `fd`）只登记 `LazyVma` 权限范围，不在映射时分配物理页；页面在用户访问闭包、非写页故障（`handle_lazy_page_fault`）或可写 COW/延迟页写故障（`handle_fault`）时按需映射并清零。
- 未设置 `MAP_ANONYMOUS` 且 `fd < 0` 返回 `EBADF`；`fd` 指向打开文件时读取该文件当前内容作为文件映射内容（文件映射为非按需的急切数据装载，读取方式与 `read_file`/快照一致）。
- `MAP_FIXED`（`0x10`）：映射前经 `MmState::unmap_range` 解除目标范围内旧映射与 VMA 覆盖，再建立新映射，不复用旧内容；普通非 `MAP_FIXED` 映射不会主动解除已有映射。

### `munmap`

- 要求页对齐且 `len > 0`。
- 通过 `MmState` 移除范围内 VMA、清除驻留记录并解除对应页表映射；同时解除与 `shm_regions` 相交的共享映射页，但 `shm_regions` 登记只在 `shmdt` 中移除。
- 不维护独立页表 VMA 树；VMA 记录位于 `MmState`。

### `mprotect`

- 要求页对齐；更新 `MmState` 范围内 `LazyVma` 权限，并对已驻留页更新 PTE 权限与刷新 TLB。
- 对 COW 页更新权限时仍保持硬件写位清除，直到 COW 解析完成。
- 两者按页操作，不维护独立页表 VMA 树。

## SysV 共享内存

实现位于 `kernel/src/task/process.rs`，系统调用注册于 `mm::api`：

- 全局 `SHM_TABLE` 保存 `ShmSegment { key, size, frames: Vec<Arc<FrameTracker>> }`。
- `shmget`（194）：
  - `size` 向上取整到页，要求非零且不超过 `MAX_SINGLE_ALLOC_BYTES`（20 MiB）。
  - `key != 0` 按 key 查已有段：大小足够直接返回 id；不足返回 `EINVAL`；不存在时要求 `IPC_CREAT=0o1000`，否则 `ENOENT`。
  - `key == 0` 总是新建；新建时急切分配并清零全部页帧；id 从 1 递增并回绕避开 0。
- `shmat`（196）：
  - `SHM_RDONLY=0o10000` 选择只读，否则读写。
  - 将段内各帧经 `AddressSpace::map_shared_frame` 急切映射到当前地址空间，并登记 `LazyVma` 与 `shm_regions`。
  - `shmaddr == 0` 经 `allocate_mmap_addr` 从 `mmap_next` 分配并推进 `mmap_next`；非零地址向下页对齐，拒绝与已有 VMA、内核 identity 相交或越界（`EINVAL`）。
  - 映射失败回滚已映射前缀并返回 `ENOMEM`。
- `shmdt`（197）：要求 4 KiB 对齐且地址等于某次挂接起点（否则 `EINVAL`）；解除当前进程对应页表映射、驻留记录与 VMA 范围；段与页帧保留。
- `shmctl`（195）：仅实现 `IPC_RMID=0`，从段表移除段并返回 0，否则 `EINVAL`。
- 限制见 [limits.md](../limits.md)（`shmdt` 不影响其他挂接、无 attach 计数与自动回收、无权限检查、无 `IPC_STAT`/`IPC_SET`/`IPC_INFO`）。

## 解除链接文件与内存映射

- `unlinkat` 通过 `Vfs::unlink` 删除路径并移交 `(data, FileMeta)`；若存在活描述符，经 `fs::fd::detach_path` 把所有指向该路径的 `FileDescription` 切换为共享内存快照（`data`、`FileMeta`，`nlink` 减一）。
- 现有 fd 的 `read`/`write`/`pread64`/`pwrite64`/`ftruncate`/`lseek`/`fstat` 均作用于快照；`mmap` 用快照内容建立映射而非零页。
- 这是以路径为键的快照，不是真实 inode 引用；不复制数据（节点值移交），不模拟硬链接/nlink 共享，新打开无法按路径再访问。详见 [fs/fd.md](../fs/fd.md)。

## 内核 mm 入口与用户拷贝

- `kernel/src/mm/` 注册 `ostd::alloc::KernelAllocator` 为 `#[global_allocator]`；`init()` 初始化 `ostd` 堆与物理页分配器（含内容页帧锁表）。
- `copy_from_user` / `copy_to_user` 经当前进程地址空间的闭包式用户访问接口完成拷贝，越界或不可访问返回 `Errno::EFAULT`。
- `kernel/src/mm/api.rs` 注册 13 个虚存系统调用，包含 SysV 共享内存 `Shmget`、`Shmctl`、`Shmat`、`Shmdt`。
- 接口见 [kernel/mm.md](../../interface/kernel/mm.md)。

## 延迟释放与任务表

- 退出/被杀任务的旧 `SharedSpace` 进入 `TaskManager.deferred_space`，下一次任务切换后在任务锁外释放；避免在释放时重入任务锁或持有任务锁执行重清理。
- `TaskManager.procs` 使用 `BTreeMap<usize, Box<Process>>`；`find_proc`/`find_proc_mut` 使用 `get`/`get_mut`（O(log n)），并保持 `#[inline(never)]` 以避免 LoongArch 释放构建内联后错误返回 `Option<&Process>`/`Option<&mut Process>`。调度细节见 [task/scheduling.md](../task/scheduling.md)。

## 相关接口

- [kernel/mm.md](../../interface/kernel/mm.md)
- [ostd/mm/address_space.md](../../interface/ostd/mm/address_space.md)
- [task/process.md](../../interface/kernel/task/process.md)
- [fs/fd.md](../../interface/kernel/fs/fd.md)
- [已知限制](../limits.md)
