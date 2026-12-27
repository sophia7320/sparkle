# `ostd::mm`

源码：`ostd/src/mm/mod.rs`。

物理页分配与地址空间模块入口：重导出地址类型、`UserPerm`、`FrameTracker`、`AddressSpace` 与页表类型（`PageTable` 为 `AddressSpace` 别名），提供物理帧分配器及帧锁表自检入口；`PagingArch` 以 `pub(crate)` 重导出供 `hal::paging::Arch` 实现。

## 重导出

```rust
pub use ax_memory_addr::{MemoryAddr, PhysAddr, VirtAddr};
ax_memory_addr::def_usize_addr! {
    /// 用户进程地址空间中的虚拟地址。
    pub type UserAddr;
}
ax_memory_addr::def_usize_addr_formatter! { UserAddr = "UA:{}"; }

mod address_space;
pub use address_space::AddressSpace;
pub(crate) use address_space::PagingArch;
pub use address_space::{PageTable, RootPageNumber};
pub use frame::FrameTracker;
pub use crate::hal::PAGE_SIZE; // 4096
```

- `AddressSpace`、`RootPageNumber`、`PageTable`（`AddressSpace` 的类型别名）定义在 `mm/address_space/table.rs`；`PagingArch` 定义在 `mm/address_space/paging.rs`。

- `PhysAddr`、`VirtAddr`、`UserAddr` 均实现 `ax_memory_addr::MemoryAddr`（对齐、加偏移、checked/wrapping 算术等）。
- `UserAddr` 是 `usize` 包装类型，默认格式化前缀 `UA:`；`UserAddr::default()` 为 0。

## `UserPerm`

```rust
bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct UserPerm: u8 {
        const READ = 1;
        const WRITE = 2;
        const EXEC = 4;
    }
}
```

- 表示用户页访问权限；空集合表示无读/写/执行权限。

## 物理帧分配器

```rust
const FRAME_ORDER: usize = 33;
static FRAMES: LockedFrameAllocator<FRAME_ORDER>;
static INIT: AtomicBool;

/// 以字节区间 `[start, end)` 初始化帧分配器与内容页锁表。
pub fn init(start: PhysAddr, end: PhysAddr);

/// 分配 `count` 个连续页；按 2 的幂向上取整并返回首页物理地址。
pub fn alloc_pages(count: usize) -> Option<PhysAddr>;

/// 归还由 `alloc_pages` 返回的 `count` 个页。
pub fn free_pages(addr: PhysAddr, count: usize);
```

- `init`：若 `start >= end` 或已初始化（`INIT.swap(true, AcqRel)` 为真）直接返回；否则断言 `start`、`end` 按 `PAGE_SIZE` 对齐，调用 `frame_lock::init(start, end)`（其断言页数不超过 `FRAME_POOL_BYTES / PAGE_SIZE`），并把 `[start / PAGE_SIZE, end / PAGE_SIZE)` 加入 buddy 分配器。
- `alloc_pages`：`count == 0` 返回 `None`；否则以 `FRAMES.lock()` 分配并返回 `frame * PAGE_SIZE`。`LockedFrameAllocator` 内部为自旋锁。
- `free_pages`：`count == 0` 或地址未按 `PAGE_SIZE` 对齐时 `debug_assert!(false)` 并返回（release 下静默返回）；否则归还 `[addr / PAGE_SIZE, +count)`。
- 仅首次 `init` 生效；调用前需完成物理内存区间确定（见 `hal::ram_range`）。

## 自检

```rust
/// 校验帧锁表的范围、索引与互斥不变量；要求已调用 `init`。
#[doc(hidden)]
pub fn frame_lock_self_check() -> Result<(), &'static str>;
```

- 委托 `frame_lock::self_check()`；供测试内核（`tests/src/frame_lock.rs`）校验帧锁表。

## 内部模块

```rust
mod address_space;          // 地址空间与通用页表遍历；paging.rs 定义 PagingArch，table.rs 定义 AddressSpace/PageTable 别名/RootPageNumber
mod frame;                  // FrameTracker，见 frame.md
pub(crate) mod frame_lock;  // 内容页帧锁表，见 frame_lock.md
```

## 不变量与信任边界

- 物理页帧区间 `[start, end)` 与内核镜像、堆、MMIO 不重叠；所有 alloc/free 地址页对齐。
- buddy 元数据结构为信任边界；`LockedFrameAllocator` 的原子/自旋语义由 `spin` 与 `buddy_system_allocator` 提供。
- 零成本：页帧分配直接调用 buddy 算法，无每页元数据分配；`UserPerm` 为单字节位标志。
