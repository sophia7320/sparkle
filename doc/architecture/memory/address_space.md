# 地址空间、页表与用户访问

[架构总览](../README.md) / [内存子系统](README.md) / 地址空间

## 组件与类型

- **`AddressSpace`**（`PageTable` 类型别名）：位于 `ostd::mm::address_space`，承载架构无关的页表遍历、映射/权限更新、COW、fork、TLB 刷新与用户内存访问闭包。
- **`RootPageNumber`**：根页表物理页号，与页表页集合分开保存，避免把根物理页号混入页表页存储。
- **`TablePage`**：页表页描述，包含页表页自身的 `FrameTracker`、可选 `meta: Option<Vec<PteMeta>>` 与原子的页锁 `RwLock<()>`。
- **`PteMeta`**：叶页表页元数据，保存 `frame: Option<Arc<FrameTracker>>`、`writable`、`cow`、`shared`、`dirty`。
- **`PagingArch` trait**：`ostd::hal::paging::Arch` 在 riscv64、loongarch64 与 host 上实现；方法覆盖 `SUPPORTED`、`LEVELS`、`is_table`、`is_valid`、`is_user`、`table_phys`、`encode_table`、`encode_leaf`、`replace_perm`、`pte_perm`、`clear_write`、`map_kernel`，仅负责 PTE 编解码、权限转换、硬件写位清除与内核 identity 映射钩子。
- **`AddressSpace` 主要方法**：`new`、`map_user_page`、`map_user_page_no_flush`、`map_shared_frame`、`set_user_page_perm`、`set_user_page_perm_no_flush`、`unmap_user_page`、`resolve_cow`、`fork`、`activate`、`root_phys_addr`、`with_user_read`、`with_user_write`、`read_user`、`write_user`。

接口签名与不变量见 [ostd/mm/address_space.md](../../interface/ostd/mm/address_space.md) 与 [ostd/hal/paging.md](../../interface/ostd/hal/paging.md)。

## 页表与元数据规则

1. 叶页表页的 `PteMeta` 按需分配：`ensure_meta` 在首次写入/更新该页表页时预留并初始化 512 项；非叶页表页不分配元数据数组。
2. `PteMeta.writable` 表示逻辑写权限，与硬件写位分离；`cow=true` 的页在 PTE 写入与权限更新时硬件写位保持清除（riscv64 `PTE_W`、loongarch64 `PTE_D`）。
3. `resolve_cow` 只允许解析逻辑 `writable` 的 COW 页；只读 COW 页即使经 `mprotect`/重映射更新权限也保持硬件写位清除，直到解析完成。
4. `shared=true` 标记经 `map_shared_frame` 建立的真正共享映射（SysV 共享内存），不参与 COW；`fork` 时父子双方保持共享与原权限。
5. `fork` 通过 `fork_table` 递归匹配父页表结构，直接分配或复用子页表页；`fork_leaf_table` 在一个叶页写锁周期内扫描父叶页并写入子 PTE/元数据，同时完成父页 COW 标记，避免每个叶页重新从根遍历页表。
6. `map_shared_frame(va, perm, frame)`：将已分配帧以 `cow=false, shared=true` 映射到向下页对齐的 `va`；要求该地址尚无有效叶项且 `va < USER_VA_LIMIT`；按 `perm` 编码 PTE（含 `WRITE` 则置硬件写位）；失败返回 `false`；不自行刷新 TLB。
7. 硬件页表不维护 VMA 树；进程共享层的 `MmState` 保存 `LazyVma` 权限范围、`resident` 与 `shm_regions`（见 [vm.md](vm.md)）。页面权限、COW、`shared` 与 dirty 状态仍以叶 PTE 元数据为唯一硬件依据。

## TLB 与激活

- 所有映射、权限更新、解除映射、COW 解析、fork 与地址空间切换在硬件页表更新后刷新 TLB：riscv64 使用 `sfence.vma`（`flush_tlb`），loongarch64 使用 `dbar 0` + `invtlb 0x0` + `dbar 0`。
- `switch_root` 与 `enter_user_root` 也会刷新 TLB；地址空间切换保证使用新根页表。
- ELF 装载在新地址空间尚未激活时使用 `map_user_page_no_flush` / `set_user_page_perm_no_flush`，避免逐页刷新；随后 `activate` / `switch_root` 一次刷新 TLB 再进入用户态。
- `SharedSpace` 缓存根物理地址，并以 `ACTIVE_ROOT: AtomicU64` 跟踪当前已激活根；`activate()` 仅在根变化时执行 `switch_root` 与 TLB 刷新，避免每个系统调用重复写 `satp`/`PGDL`。
- `SharedSpaceInner` 释放时清除匹配的 `ACTIVE_ROOT`，防止根页表物理页被复用时跳过切换。
- 内核 image/MMIO 映射：riscv64 在每份用户根页表建立 `kernel_identity_range` 与 `mmio_identity_range` identity 映射，trap 进入内核无需切换根页表；loongarch64 通过 DMW0 直接映射访问低 PLV0 identity 区域，用户页表只映射用户空间。

## 页表页锁

- 每个 `TablePage` 拥有独立 `RwLock<()>`。
- 读取表项、解析页表路径在目标页表页读锁下完成；修改 PTE、读写 `PteMeta` 在目标页表页写锁下完成。
- `read_entry`、`write_entry`、`write_entry_meta`、`update_entry_perm`、`fork_leaf_table` 是页表页锁的访问边界；`fork` 在子叶页写锁下直接写入子 PTE 与 `PteMeta`，并在父叶页写锁下清除可写 PTE 的写位、设置 `meta.cow=true`。
- 叶页表解析在读取帧 `Arc<FrameTracker>` 后释放页表页锁；页表页锁不跨入用户访问闭包。

## 用户内存访问闭包

`SharedSpace::with_user_read` / `with_user_write` 与底层 `AddressSpace` 闭包接口遵循固定顺序：

1. **延迟页映射**：先在 `MmState` 锁下调用 `map_lazy_range`，按 `LazyVma` 权限将请求范围内未驻留匿名页映射为真实页。读访问要求 VMA 具有 `READ` 或 `WRITE`，写访问要求 `WRITE`；无法满足返回 `None`。随后进入地址空间闭包接口。
2. **范围校验与分页**：地址空间侧校验范围不越过 `USER_VA_LIMIT`（使用 `checked_add` 防溢出）；按页拆分。单页范围直接解析该页，以内容页帧锁与栈上单元素切片调用闭包，不分配 `Vec`；多页范围逐页在叶页表读锁下解析并 `clone` 该页 `FrameTracker` 的 `Arc`，随后释放页表锁。
3. **写前 COW**：写访问在解析每页前调用 `resolve_cow`；遇到可写 COW 页先复制并安装私有可写页，只读页返回失败。
4. **PFN 校验**：写访问要求同一缓冲区各页 PFN 互不重复（否则返回 `None`，避免多个 `&mut` 切片别名）；读访问对 PFN 排序去重；写访问还要求去重后数量等于页数。
5. **加锁**：按 PFN 升序依次获取内容页帧锁的读 guard（读接口）或写 guard（写接口），并保持到闭包结束；`FrameTracker` 的 `Arc` 防止页框在闭包期间释放。
6. **交付闭包**：多页时按页构造 `&[&[u8]]` 或 `&mut [&mut [u8]]` 切片组并交给闭包：

```rust
with_user_read<R>(&self, addr: usize, len: usize, f: impl FnOnce(&[&[u8]]) -> R) -> Option<R>
with_user_write<R>(&mut self, addr: usize, len: usize, f: impl FnOnce(&mut [&mut [u8]]) -> R) -> Option<R>
```

约束与边界：

- 切片跨页不保证物理连续；类型转换在 `ostd` 之外按切片处理，不能跨切片直接 `cast`。
- 闭包内禁止阻塞 I/O、重 CPU 计算或再次进入用户态拷贝；锁为自旋锁。
- `read_user` / `write_user` 是单段字节 buffer 的便利封装；`kernel::mm::copy_from_user` / `copy_to_user`、`getdents64` 等通过当前进程的 `SharedSpace`/`AddressSpace` 使用闭包接口，不向调用者返回裸物理地址。
- 越界、未映射、缺少读/写权限、未分配元数据或页表查询失败均返回 `None`。
- 当前所有返回用户页表翻译结果的路径都受页表页锁/内容页帧锁保护或返回按页切片，不存在可越界的裸用户切片接口。

## 相关接口

- [ostd/mm/address_space.md](../../interface/ostd/mm/address_space.md)
- [ostd/mm/frame_lock.md](../../interface/ostd/mm/frame_lock.md)
- [ostd/task.md](../../interface/ostd/task.md)
- [task/process.md](../../interface/kernel/task/process.md)
- [内存虚存策略](vm.md)
