# `ostd::mm::address_space`

源码：`ostd/src/mm/address_space/mod.rs`、`ostd/src/mm/address_space/paging.rs`、`ostd/src/mm/address_space/table.rs`。

架构无关的地址空间实现：`AddressSpace` 拥有根页表页与全部后代页表页，并实现通用的页表遍历、用户页映射、真共享帧映射（`map_shared_frame`）、COW、`fork`、内容页帧锁与闭包式用户内存访问；架构差异通过 `PagingArch` trait 注入。

```rust
mod paging;
mod table;
pub(crate) use paging::PagingArch;
pub use table::{AddressSpace, PageTable, RootPageNumber};
```

- `PagingArch` 为 crate 内部 trait（`crate::mm::PagingArch`），当前实现为 `crate::hal::paging::Arch`（见 `ostd/hal/paging.md`）。
- `RootPageNumber`、`AddressSpace` 定义在 `table.rs`；`PageTable` 是 `AddressSpace` 的类型别名；三者由 `ostd::mm` 公开重导出（`ostd::mm::{AddressSpace, PageTable, RootPageNumber}`）。

## `RootPageNumber`

```rust
/// 页表根页的物理页号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootPageNumber(usize); // 私有字段：根页号（物理地址 / PAGE_SIZE）

impl RootPageNumber {
    pub const fn from_phys(phys_addr: PhysAddr) -> Self; // 存储 phys_addr / PAGE_SIZE
    pub const fn pfn(self) -> usize;
    pub const fn phys_addr(self) -> PhysAddr;            // pfn * PAGE_SIZE
}
```

## `PagingArch` trait（`pub(crate)`）

```rust
/// 架构页表项编码与内核映射钩子。
pub(crate) trait PagingArch {
    /// 目标是否实现用户页表。
    const SUPPORTED: bool;
    /// 从根页表页到叶页表的层级数。
    const LEVELS: usize;

    /// `pte` 是否引用下级页表页。
    fn is_table(pte: u64) -> bool;
    /// `pte` 是否为有效叶项。
    fn is_valid(pte: u64) -> bool;
    /// `pte` 是否为用户态可访问的叶项。
    fn is_user(pte: u64) -> bool;
    /// 解码页表项引用的物理地址。
    fn table_phys(pte: u64) -> Option<PhysAddr>;
    /// 编码下级页表页引用。
    fn encode_table(phys: PhysAddr) -> u64;
    /// 编码物理地址为 `phys` 的用户叶项。
    fn encode_leaf(phys: PhysAddr, perm: UserPerm) -> u64;
    /// 仅替换已有叶项的权限位。
    fn replace_perm(pte: u64, perm: UserPerm) -> u64;
    /// 解码叶项权限。
    fn pte_perm(pte: u64) -> UserPerm;
    /// 清除叶项的硬件写位（RISC-V `PTE_W` / LoongArch `PTE_D`）。
    fn clear_write(pte: u64) -> u64;
    /// 在新地址空间中建立架构要求的内核 identity 映射；默认成功。
    fn map_kernel(_space: &mut AddressSpace) -> bool { true }
}
```

- `table.rs` 以 `use crate::hal::paging::Arch as ActivePaging;` 固定使用当前平台实现。
- `is_table` 与 `is_valid` 区分“指向下一级页表的中间项”与“叶项”；`encode_table` 产生的项必须满足 `is_table` 且 `table_phys` 可还原物理地址。
- `replace_perm` 保留物理地址与页表项状态位，只替换读/写/执行权限位；`pte_perm` 为 `replace_perm` 的逆解码。
- `clear_write` 清除硬件写位但保留逻辑权限语义；配合 `PteMeta::writable`/`PteMeta::cow` 实现 COW。

## `AddressSpace` 与 `PageTable` 别名

```rust
pub struct AddressSpace {
    root: RootPageNumber,     // 私有：根页表页号
    tables: Vec<TablePage>,   // 私有：根页表页与全部后代页表页的描述符
}

/// `AddressSpace` 的页表类型别名；所有页表操作即 `AddressSpace` 方法。
pub type PageTable = AddressSpace;
```

- 所有字段私有；`AddressSpace` 唯一拥有全部页表页（`TablePage::frame: FrameTracker`）与每叶项内容页引用（`PteMeta::frame: Arc<FrameTracker>`）。
- `PageTable` 不是独立类型，而是 `AddressSpace` 的别名；不存在架构专用的 `PageTable` 实现或 host 专用 stub 类型。

### 公共方法

```rust
impl AddressSpace {
    pub fn new() -> Option<Self>;
    pub fn root_number(&self) -> RootPageNumber;
    pub fn root_phys_addr(&self) -> PhysAddr;

    pub fn map_user_page(&mut self, va: UserAddr, perm: UserPerm) -> bool;
    pub fn map_user_page_no_flush(&mut self, va: UserAddr, perm: UserPerm) -> bool;
    pub fn map_shared_frame(
        &mut self,
        va: UserAddr,
        perm: UserPerm,
        frame: Arc<FrameTracker>,
    ) -> bool;
    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: UserPerm) -> bool;
    pub fn set_user_page_perm_no_flush(&mut self, va: UserAddr, perm: UserPerm) -> bool;
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool;
    pub fn resolve_cow(&mut self, va: UserAddr) -> bool;
    pub fn fork(&mut self) -> Option<Self>;

    pub fn with_user_read<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&[&[u8]]) -> R,
    ) -> Option<R>;
    pub fn with_user_write<R>(
        &mut self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R>;

    pub fn read_user(&self, addr: UserAddr, data: &mut [u8]) -> bool;
    pub fn write_user(&mut self, addr: UserAddr, data: &[u8]) -> bool;

    pub fn activate(&self);
}
```

#### 构造、根与激活

- `new()`：若 `ActivePaging::SUPPORTED == false` 直接返回 `None`（host 回退）；否则分配零填充根页表页（`TablePage::new()`，`FrameTracker::alloc_zeroed(1)`），建立 `tables`，调用 `ActivePaging::map_kernel(&mut space)` 建立架构内核 identity 映射；任一步失败返回 `None`（已构造的页表页随 `drop` 释放）。
  - riscv64：`Arch::map_kernel` 建立内核 2 MiB identity 映射与 MMIO 4 KiB identity 映射。
  - loongarch64：`Arch::map_kernel` 使用默认实现返回 `true`（内核低地址直映由启动期 `DMW0` 完成）。
- `root_number()`：返回根页表页号。
- `root_phys_addr()`：返回根页表页物理地址（供 `activate`、`switch_root` 与页表切换使用）。
- `activate(&self)`：调用 `hal::switch_root(self.root_phys_addr())` 切换当前硬件页表根。

#### 用户页映射与 COW

- `map_user_page_no_flush(va, perm)`：与 `map_user_page` 相同的映射/权限更新语义但不调用 `flush_tlb()`；调用者必须在用户态访问前刷新 TLB 或切换到该地址空间（`activate`/`switch_root` 会刷新）。
- `set_user_page_perm_no_flush(va, perm)`：与 `set_user_page_perm` 相同但不调用 `flush_tlb()`；调用者必须随后刷新 TLB 或切换地址空间。
- `map_user_page(va, perm)`：
  - `va = va.align_down_4k()`；`va >= USER_VA_LIMIT` 返回 `false`。
  - 若该页已有有效叶项：要求 `ActivePaging::is_user(pte)`（非用户页返回 `false`）；以 `ActivePaging::replace_perm(pte, perm)` 更新权限并经 `update_entry_perm` 安装，`flush_tlb()`，返回 `true`。**若该页为 COW 页，`update_entry_perm` 会清除硬件写位**，只更新逻辑 `writable`，写权限在 `resolve_cow` 后才生效。
  - 否则沿 `LEVELS` 级页表确保叶页表存在（按需分配并链接子页表页），分配零填充用户页（`FrameTracker::alloc_zeroed(1)`），写入 `ActivePaging::encode_leaf(phys, perm)` 与 `PteMeta { frame: Some(Arc::new(frame)), writable: perm.contains(WRITE), cow: false, shared: false, dirty: false }`，`flush_tlb()`。OOM 或元数据分配失败返回 `false`。
- `map_shared_frame(va, perm, frame)`：将调用方提供的已分配 `Arc<FrameTracker>` 以真正共享方式映射到 `va`（向下页对齐）；要求 `va < USER_VA_LIMIT` 且该地址尚无有效叶项，否则返回 `false`。写入按 `perm` 编码的叶 PTE（含 `WRITE` 则硬件写位有效）与 `PteMeta { frame: Some(frame), writable: perm.contains(WRITE), cow: false, shared: true, dirty: false }`，不进行 `clear_write`；页表分配或元数据写入失败返回 `false`。不自行调用 `flush_tlb()`。同一帧可被多个地址空间/页表项通过同一 `Arc<FrameTracker>` 共享；只读映射（无 `WRITE`）在写访问闭包中因 `writable == false` 被拒绝。
- `set_user_page_perm(va, perm)`：对已存在用户叶项替换权限（`replace_perm` + `update_entry_perm`）并 `flush_tlb()`；页不存在、非用户页或 `va >= USER_VA_LIMIT` 返回 `false`。COW 页同样保留硬件写位清除。
- `unmap_user_page(va)`：对已存在用户叶项写入 0 并把元数据重置为 `PteMeta::default()`（释放 `Arc<FrameTracker>`，最后一个引用释放时归还帧分配器），`flush_tlb()`；页不存在或非用户页返回 `false`。
- `resolve_cow(va)`：
  - `va = va.align_down_4k()`；`va >= USER_VA_LIMIT` 或无叶表/无有效用户叶项/无元数据返回 `false`。
  - `!meta.writable` 返回 `false`。
  - `!meta.cow` 时返回 `ActivePaging::pte_perm(pte).contains(UserPerm::WRITE)`（已是可写普通页时返回 `true`，不分配）。
  - COW 页：分配零填充新页，`copy_nonoverlapping` 复制 `PAGE_SIZE` 字节旧页，以 `ActivePaging::encode_leaf(new_phys, pte_perm(pte) | UserPerm::WRITE)` 安装新项与 `PteMeta { frame: Some(Arc::new(new_frame)), writable: true, cow: false, dirty: true }`，`flush_tlb()`，返回 `true`。OOM 或元数据写入失败返回 `false`。
  - 替换后旧 `Arc<FrameTracker>` 引用释放；若父/子共享中的另一侧仍持有旧页 `Arc`，旧页保留。
- `fork(&mut self)`：要求 `&mut self`（fork 期间独占父页表以标记父页 COW）。创建新空间（`Self::new()?`，同样建立内核 identity 映射），通过 `fork_table` 从父根递归匹配各级页表项：对每个父中间表项调用子空间 `ensure_child` 直接分配或复用子页表页，进入叶层后调用 `fork_leaf_table`：
  - `fork_leaf_table` 同时持有父叶页与子叶页写锁扫描全部叶项；父表无元数据时直接返回，子叶页在写入前按需 `ensure_meta`。仅处理有效用户叶项（`is_valid && is_user` 且元数据含 `frame`）；非用户项（例如内核 identity 叶项）跳过，子叶项保持无效。
  - 对每个用户叶项：`perm = pte_perm(pte)`，按父元数据 `writable` 设置或清除 `UserPerm::WRITE`。若 `meta.shared == true`（`map_shared_frame` 建立的共享映射）：子 PTE 使用同一 `Arc<FrameTracker>` 与 `perm` 编码为 `cow=false, shared=true`，不调用 `clear_write`，父 PTE/元数据保持不变。否则（普通页）：子 PTE 经 `clear_write` 后直接写入并记录 `cow=true, shared=false`，父 PTE 若可写则在同一父叶页写锁下写入 `clear_write(pte)` 并置 `meta.cow = true`（只读页保留 `writable=false`）。
  - 因此两架构统一：`shared=true` 的页在 fork 后父子双方仍共享同一帧并按权限保持可写/只读，不产生 COW；其余用户页在 fork 后父子双方均标记 COW（只读页 `meta.writable == false`，保留只读语义）。每个叶表只在叶页写锁内完成一次扫描、子 PTE/元数据写入与父 COW 标记，不再按叶项从根遍历或调用 `map_shared_page`。失败返回 `None`（部分构造的子空间随 `drop` 释放）。
  - 成功后 `flush_tlb()`。

#### 闭包式用户内存访问

- `with_user_read(addr, len, f)`：
  - `len == 0`：以空切片数组调用 `f`。
  - 否则检查 `addr + len` 不溢出且 `<= USER_VA_LIMIT`；按页拆分（首页从 `addr & !(PAGE_SIZE - 1)` 起算页数，每段 `chunk = min(end - start, PAGE_SIZE - page_off)`），单页范围直接获取内容页帧读锁并以栈上单元素切片数组调用 `f`，跳过 `Vec` 分配与排序去重；多页路径逐页经 `frame_for_va(va, false)` 翻译：要求有效、用户页、`pte_perm` 含 `READ` 且有元数据帧引用。
  - 收集按 PFN 去重排序后的内容页帧读锁（`frame_lock::lock_for(pfn * PAGE_SIZE).map(|l| l.read())`，任一页缺少受管内容锁返回 `None`）；在锁与 `Arc` 引用持有期间，从物理直接映射构造 `&[u8]` 页切片数组并调用 `f`；返回 `Some(f(&buffers))`。
- `with_user_write(addr, len, f)`：
  - 形式同上但要求 `&mut self`、`UserPerm::WRITE`；单页范围先 `resolve_cow` 后直接取内容页帧写锁并以栈上单元素可变切片数组调用 `f`，无堆分配；多页路径每页先 `resolve_cow`（非可写页/非 COW 页返回 `false` 导致整体 `None`），再 `frame_for_va(va, true)`。
  - 若区间内出现重复 PFN（同一物理页被多个虚拟页映射）则返回 `None`（避免重叠可变切片）。
  - 按 PFN 升序对去重后的每页获取内容页帧写锁；在锁与 `Arc` 持有期间构造 `&mut [u8]` 切片数组并调用 `f`；返回 `Some(f(&mut buffers))`。
- 两个闭包接口的切片仅在 `f` 调用期间有效；调用返回后内容锁守卫与帧引用释放。闭包内不得执行阻塞 I/O、可能触发缺页的访问或重 CPU 计算。
- `read_user(addr, data)`：`with_user_read` 内逐字节复制到 `data`；失败返回 `false`。
- `write_user(addr, data)`：`with_user_write` 内逐字节复制到用户内存；失败返回 `false`；要求 `&mut self`。

### 内部表示（非公共 API）

```rust
struct TablePage {
    frame: FrameTracker,          // 页表页（零填充分配）
    meta: Option<Vec<PteMeta>>,   // 每叶项元数据，按需分配 512 项（ENTRIES_PER_TABLE）
    lock: RwLock<()>,             // 页表页锁：保护 PTE 读写
}

#[derive(Default)]
struct PteMeta {
    frame: Option<Arc<FrameTracker>>, // 叶项拥有的内容页；共享/COW 时多个叶项持有同一 Arc
    writable: bool,                   // 逻辑写权限（COW 页硬件写位被清除时仍可记录“本应可写”）
    cow: bool,                        // 与其他地址空间共享的 COW 页
    shared: bool,                     // 真共享帧映射（map_shared_frame）；fork 保持共享、不转 COW
    dirty: bool,                      // COW 解析后标记（诊断用途）
}
```

- 通用索引：`INDEX_BITS = 9`、`ENTRIES_PER_TABLE = 512`；`index(raw, level) = (raw >> (12 + 9 * level)) & 511`。`LEVELS` 由 `PagingArch` 提供（riscv64 3 级 Sv39；loongarch64 4 级）。
- 内部方法（私有或 `pub(crate)`）：
  - `pub(crate) fn read_entry(&self, table_index: usize, entry_index: usize) -> u64`：页表页读锁下 volatile 读 PTE（通用单表项读取；`fork_table` 的非叶层改为父表读锁下批量收集子分支后再递归）。
  - `pub(crate) fn write_entry(&mut self, table_index: usize, entry_index: usize, value: u64)`：页表页写锁下 volatile 写 PTE（供后端 `map_kernel` 建立内核映射）。
  - `pub(crate) fn ensure_child(&mut self, parent: usize, entry: usize) -> Option<usize>`：PTE 为 0 时分配子页表页、写入 `encode_table` 并压入 `tables`；否则要求 `is_table` 并通过 `table_phys` 查找已有表项索引；冲突或 OOM 返回 `None`。
  - `write_entry_meta`：在页表页写锁下同时写 PTE 与 `PteMeta`（先 `ensure_meta`，失败则不安装 PTE）。
  - `update_entry_perm`：写锁下读取 `meta.cow`，若为 COW 页则 `ActivePaging::clear_write(value)`，写 PTE 并更新 `meta.writable`。
  - `leaf_location`/`find_leaf`/`frame_for_va`/`map_shared_page(va, perm, frame, cow, shared)`/`fork_table`/`fork_leaf_table`：通用遍历、真共享与 COW 辅助；`fork_table` 递归匹配父页表结构并直接构造子页表（非叶层在父表读锁下一次性收集所有子表分支，避免逐项取锁），`fork_leaf_table` 在父/子叶页写锁下直接写入子 PTE 与 `PteMeta` 并清除父 COW 页硬件写位；`table_index` 按物理地址在 `tables` 中线性查找子页表。

## 不变量

- 每个有效用户叶项的 `PteMeta::frame` 持有 `Arc<FrameTracker>`；`unmap_user_page`/替换后旧引用释放，帧在最后一个引用释放时归还分配器。
- 所有 PTE 与 `PteMeta` 修改在对应 `TablePage::lock` 写锁下完成；读取在页表页读锁下完成；PTE 页内容经 `read_volatile`/`write_volatile` 访问。
- 任何映射修改（`map_user_page`、`set_user_page_perm`、`unmap_user_page`、`resolve_cow`、`fork`）完成后调用 `flush_tlb()`；`fork` 在整体复制完成后统一刷新，`map_shared_frame` 只安装 PTE/元数据、不自行刷新 TLB。
- 内核 identity 映射（riscv64 `Arch::map_kernel` 建立）不带用户标志且无 `PteMeta::frame`，不被用户页操作（要求 `is_user`）修改或解除；`fork` 跳过非用户项，子空间由 `new()` 重建内核映射。
- COW 保护：fork 后普通用户页父子双方硬件写位均被清除（`clear_write`）；`meta.cow == true` 的页即使经 `map_user_page`/`set_user_page_perm` 扩展权限也保持硬件不可写，直到 `resolve_cow` 安装私有页。`shared=true` 的页不标记 COW，fork 后父子双方保持原来的共享与写权限。
- 写访问不产生非共享物理页的可写别名：`with_user_write` 先逐页 `resolve_cow` 并要求逻辑可写，且拒绝区间内重复 PFN；只读共享页因 `meta.writable == false` 无法解析 COW（写路径失败）。`shared=true` 映射按设计允许多个地址空间对同一物理帧的可写共享，同一进程单次 `with_user_write` 缓冲区内仍拒绝重复 PFN。
- `AddressSpace` 析构时由 `FrameTracker` 释放全部页表页；已映射内容页由 `PteMeta` 的 `Arc` 引用管理，随叶项清除/替换自然释放；`shared=true` 的帧可能同时由其他地址空间或共享内存段表持有 `Arc<FrameTracker>`，解除一个页表项只减少引用计数。

## 锁与内存序

- 页表页锁（`TablePage::lock: RwLock<()>`）与内容页帧锁（`frame_lock` 表）分离：翻译/PTE 修改仅短持页表页锁并随即释放，之后才获取内容页帧锁（按 PFN 升序），无嵌套反转。
- `with_user_read` 对 PFN 去重后逐个获取读锁（读锁可重入共享）；`with_user_write` 要求 PFN 不重复并逐个获取写锁；任一 `lock_for` 返回 `None`（非受管物理页）则整体返回 `None`。
- PTE 修改后通过 `flush_tlb()` 对硬件可见（riscv64 `sfence.vma`；loongarch64 `dbar 0; invtlb 0x0; dbar 0`）。
- `ensure_child` 在页表页写锁下写入子页表指针；`write_entry_meta` 在同一写锁下同时更新 PTE 与元数据。

## 信任边界与 `unsafe`

- `unsafe` 用于：通过页表物理地址裸指针读写 PTE（`read_volatile`/`write_volatile`）；`resolve_cow` 中物理帧之间的 `copy_nonoverlapping`；`with_user_*` 中由物理直接映射地址构造 `&[u8]`/`&mut [u8]`。
- 安全检查（页对齐、`USER_VA_LIMIT`、`is_table`/`is_valid`/`is_user`/权限位、重复 PFN、内容页帧锁存在性、`Arc` 保活）均在 `unsafe` 前完成；切片不逃出闭包。
- 信任边界：`PagingArch` 实现的 PTE 编码/解码正确性、硬件页表遍历与 TLB 重填、物理直接映射覆盖全部受管 RAM、`FrameTracker` 帧元数据一致性。`map_shared_frame` 接受调用方持有的已分配 `Arc<FrameTracker>`（共享映射生命周期由 `Arc` 维持），`unsafe` 面未因共享映射扩大。

## 零成本

- 页表操作直接读写硬件 PTE，无影子页表；`PagingArch` 为编译期静态分派（`Arch` 关联函数），无虚表或运行时架构判断。
- 每页表页元数据在首次写入叶项时一次性分配 512 项；`with_user_*` 的常见单页路径不分配堆内存，多页路径按页数线性进行 `Arc` 克隆、锁获取与小 `Vec` 分配，闭包内不复制用户数据；`read_user`/`write_user` 为逐字节复制封装。
