# 内存分配、帧与配置

[架构总览](../README.md) / [内存子系统](README.md) / 分配与帧

## 编译期配置

Makefile 导出 `SPARKLE_*` 环境变量；`ostd/build.rs` 声明 `rerun-if-env-changed` 并把默认值注入编译环境。Makefile 默认 `FRAME_POOL_MB=256`；未设置环境变量时 `ostd/build.rs` 与 `ostd::hal` 源码回退为 128，其余三项默认值与 Makefile 一致。

| 环境变量 | Makefile 变量 | 默认值 | 作用 |
| --- | --- | --- | --- |
| `SPARKLE_FRAME_POOL_MB` | `FRAME_POOL_MB` | 256 | 物理页池大小（MiB）；决定 `ram_range()` 与内容页帧锁表容量 |
| `SPARKLE_HEAP_MB` | `HEAP_MB` | 48 | 内核静态堆大小（MiB） |
| `SPARKLE_FRAME_CACHE_PAGES` | `FRAME_CACHE_PAGES` | 256 | 单页 `FrameTracker` 回收缓存容量（页） |
| `SPARKLE_DMA_POOL_KB` | `DMA_POOL_KB` | 64 | 静态 DMA 池大小（KiB） |

- `SPARKLE_FRAME_POOL_MB` 决定 `FRAME_LOCKS` 静态容量；loongarch64 的 `ram_range()` 以 `0x10000000` 为上限，Makefile 默认 256 MiB 配置下实际可用页池为 192 MiB。

## 内核堆

- `ostd::alloc` 在 `.bss` 中定义 4096 对齐的 `HeapStorage`，封装 `buddy_system_allocator::LockedHeap<32>`，默认 48 MiB。
- `KernelAllocator` 实现 `GlobalAlloc`；`init()` 幂等。
- 48 MiB 使 LoongArch 内核堆末尾保持在 `0x04000000` 低内存页池起点之前，并覆盖单次启动顺序执行完整官方套件（含 `unixbench` 大文件读写/拷贝）的堆峰值。
- 内核 `kernel/src/mm/` 将 `KernelAllocator` 注册为 `#[global_allocator]`。

## 物理页分配器

- `ostd::mm` 封装 `buddy_system_allocator::LockedFrameAllocator<33>`；`PAGE_SIZE = 4096`。
- `init(start, end)` 校验页对齐、忽略空区间或重复初始化，并按区间初始化内容页帧锁表。
- `alloc_pages(count)` 分配连续页；`free_pages(addr, count)` 归还。
- 多页分配/释放直接进入 buddy；单页分配/释放优先经过帧缓存。

## `FrameTracker` 与帧缓存

- `FrameTracker` 是物理页 RAII 所有权句柄，非 `Copy`/`Clone`。
- 分配时请求页数向上取整到 2 的幂；`alloc_zeroed` 将页面清零；记录对齐后的页数；`Drop` 精确归还；`leak`/`into_raw` 转移所有权。
- 单页分配优先从全局 `FRAME_CACHE: Mutex<FrameCache>` 取；单页释放优先放回缓存，达到 `SPARKLE_FRAME_CACHE_PAGES` 后归还 buddy。
- 用户内容页帧由页表 `PteMeta` 中的 `Arc<FrameTracker>` 维持生命周期；COW 共享页可被多个 PTE 共同引用。
- 帧缓存只缓存单页；页表页也通过 `FrameTracker` 持有，但其内容受页表页锁保护，不由 `FRAME_LOCKS` 保护。

相关接口：[ostd/mm/frame.md](../../interface/ostd/mm/frame.md)、[ostd/mm/frame_lock.md](../../interface/ostd/mm/frame_lock.md)。

## 内容页帧锁表

- `ostd::mm::frame_lock` 维护全局静态 `FRAME_LOCKS: [RwLock<()>; FRAME_POOL_BYTES / PAGE_SIZE]`；表项数量在编译期由 `SPARKLE_FRAME_POOL_MB` 决定。
- `ostd::mm::init` 调用 `frame_lock::init(start, end)` 记录物理页池基址与页数，并断言区间页数不超过锁表容量。
- `lock_for(phys)` 以 `(phys - pool_base) / PAGE_SIZE` 直接索引，运行时无分配、无查表；池外地址返回 `None`。
- `frame_lock_self_check()` 校验范围、相邻页索引不混叠、读写互斥与池外地址无锁。
- 内容页帧锁只保护页框内容；页表内容与 `PteMeta` 由页表页锁保护。帧生命周期由 `FrameTracker`/`Arc` 管理，锁表不负责分配、回收或引用计数。

## DMA 池

- `ostd::dma` 使用 `.bss` 静态池（默认 64 KiB），按对齐 bump 分配，不回收。
- 提供带边界与对齐断言的 volatile 读写及切片拷贝方法；`DmaBuffer` 被 `virtio` 传输与块/网络设备适配使用。
- 接口见 [ostd/dma.md](../../interface/ostd/dma.md)。

## 内核镜像与静态布局

- 链接脚本 `ostd/src/hal/linker/<arch>.ld` 定义 `.text`、`.rodata`、`.data`、`.bss` 与 64 KiB `.stack`；启动入口在进入 `kernel_main` 前清空 `.bss`。
- 因此静态堆、DMA 池与启动栈都位于内核映像的 `.bss`/`.stack` 区域，不依赖运行时堆分配即可建立初始运行环境。
- 地址类型与用户权限见 [ostd/mm/mod.md](../../interface/ostd/mm/mod.md)；地址空间映射与页表锁见 [address_space.md](address_space.md)。
