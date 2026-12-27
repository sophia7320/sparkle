# 内存子系统

[架构总览](../README.md) / 内存子系统

## 组成

| 层次 | 位置 | 职责 | 详细文档 |
| --- | --- | --- | --- |
| 内核堆/物理帧/DMA | `ostd::alloc`、`ostd::mm`、`ostd::dma` | 静态堆、buddy 物理页分配、`FrameTracker`、帧缓存、frame-lock 表、DMA 池 | [allocation.md](allocation.md) |
| 地址空间与页表 | `ostd::mm::address_space`、`ostd::hal::paging` | 页表遍历/修改、`PteMeta`、COW、fork、TLB、用户访问闭包 | [address_space.md](address_space.md) |
| 进程虚存策略 | `kernel/src/task/process.rs::SharedSpace`、`kernel/src/mm/` | `MmState`、`LazyVma`、`brk`、`mmap`/`mprotect`/`munmap`、SysV 共享内存、用户拷贝 | [vm.md](vm.md) |
| 内核 mm 入口 | `kernel/src/mm/` | 注册 `KernelAllocator`、初始化 `ostd`、`copy_from_user`/`copy_to_user`、虚存系统调用 | [vm.md](vm.md) |

## 数据流

```mermaid
flowchart LR
    sys["mm syscall / task"] --> shared["SharedSpace（Mutex<MmState> + Mutex<AddressSpace>）"]
    shared --> mmstate["MmState：LazyVma / resident / shm_regions / brk"]
    shared --> as["AddressSpace：页表页 + PteMeta + RootPageNumber"]
    as --> hal_pg["ostd::hal::paging::Arch（静态 PTE 编解码）"]
    as --> fl["FRAME_LOCKS（按物理页号索引）"]
    as --> ft["FrameTracker（Arc 共享，帧缓存）"]
    mmstate --> pages["物理页框"]
    as --> pages
```

## 锁与不变量

| 锁/机制 | 粒度 | 保护对象 | 规则 |
| --- | --- | --- | --- |
| `SharedSpaceInner.mm` | 每地址空间 | `MmState`（VMA、驻留页、`shm_regions`、`brk`、`mmap_next`） | 固定先于 `space` 获取 |
| `SharedSpaceInner.space` | 每地址空间 | `AddressSpace`（页表页集合、根页号） | `mm -> space`；进入用户访问闭包时保持 `space`、释放 `mm` |
| `TablePage` 内 `RwLock<()>` | 每页表页 | 该页的 PTE 与 `PteMeta` | 读路径读锁，修改路径写锁；解析帧后释放，不跨用户闭包 |
| `FRAME_LOCKS` | 每物理页 | 用户内容页框内容 | 按 PFN 升序获取；闭包期间持有读或写 guard |
| `FRAME_CACHE` | 全局 | 单页 `FrameTracker` 回收缓存 | 容量由 `SPARKLE_FRAME_CACHE_PAGES` 配置 |
| `KernelAllocator` | 全局 | 内核静态堆 | `LockedHeap`；初始化幂等 |

关键不变量：

- 地址空间实现是架构无关的；架构差异仅通过 `PagingArch` 的静态方法进入。
- 根页表物理页号 `RootPageNumber` 与页表页集合 `tables: Vec<TablePage>` 分开保存。
- `PteMeta` 在叶页首次写入/更新时分配；非叶页表页不分配元数据数组。
- COW 页的硬件写位始终清除；只有 `resolve_cow` 在完成复制并安装私有页后才置写权限。
- `shared=true` 的页（SysV 共享内存）不参与 COW；`fork` 时父子保持同一帧与原权限。
- `AddressSpace::fork` 通过 `fork_table`/`fork_leaf_table` 直接构造子页表：在每个父叶页与子叶页写锁内一次性写入子 PTE/元数据，并在同一父叶页写锁内清除可写 PTE 的写位、置父 `meta.cow=true`。
- 用户访问不返回裸物理地址；闭包只接收按页切分的 `&[&[u8]]` 或 `&mut [&mut [u8]]`。
- 写访问闭包要求缓冲区各页 PFN 互不重复，避免多个 `&mut` 切片指向同一物理页。
- 页表页锁与内容页帧锁是不同层次的锁；前者保护页表内容，后者保护用户内容页框。

## 相关接口

- [kernel/mm.md](../../interface/kernel/mm.md)：内核 mm 模块、用户拷贝与虚存系统调用。
- [ostd/mm/mod.md](../../interface/ostd/mm/mod.md)：地址类型、帧分配器、用户权限。
- [ostd/mm/frame.md](../../interface/ostd/mm/frame.md)：`FrameTracker`。
- [ostd/mm/frame_lock.md](../../interface/ostd/mm/frame_lock.md)：内容页帧锁表。
- [ostd/mm/address_space.md](../../interface/ostd/mm/address_space.md)：`AddressSpace`、`RootPageNumber`、`PagingArch`。
- [ostd/hal/paging.md](../../interface/ostd/hal/paging.md)：各架构页表后端契约。
- [ostd/alloc.md](../../interface/ostd/alloc.md)、[ostd/dma.md](../../interface/ostd/dma.md)。

## 锁顺序总览

跨子系统锁顺序见 [内核接口索引](../../interface/kernel/README.md)。内存内部遵循：

1. `SharedSpaceInner.mm` → `SharedSpaceInner.space`。
2. 页表页锁只覆盖 PTE/`PteMeta` 读写；解析叶页获得 `Arc<FrameTracker>` 后释放。
3. 用户闭包阶段按 PFN 升序获取 `FRAME_LOCKS` 读/写锁。
4. 用户访问闭包期间不得阻塞、睡眠、执行重 CPU 计算或再次进入用户态拷贝。
