# `ostd::mm::frame`

源码：`ostd/src/mm/frame.rs`。

`FrameTracker` 是连续物理页的 RAII 所有权句柄，附带单页帧缓存。

## 常量与内部缓存

```rust
const FRAME_CACHE_CAPACITY: usize = 256; // 默认，由 SPARKLE_FRAME_CACHE_PAGES 配置

struct FrameCache {
    pages: [usize; FRAME_CACHE_CAPACITY], // 缓存页的 PFN
    len: usize,
}
static FRAME_CACHE: Mutex<FrameCache>;

impl FrameCache {
    const fn new() -> Self;
    fn take(&mut self) -> Option<PhysAddr>;
    fn put(&mut self, phys: PhysAddr) -> bool;
}
```

- 单页缓存为 LIFO，以 `crate::sync::Mutex` 保护；`put` 在满时返回 `false`。

## `FrameTracker`

```rust
/// 拥有一段连续、2 的幂页数的物理帧；Drop 时归还。
pub struct FrameTracker {
    base: PhysAddr, // 起始物理地址；私有
    pages: usize,   // 已分配页数（2 的幂）；私有
}
```

- 实现 `Debug`、`Drop`；不实现 `Copy`/`Clone`，移动即转移所有权，避免重复释放。

### 方法

```rust
pub fn alloc(pages: usize) -> Option<Self>;
pub fn alloc_zeroed(pages: usize) -> Option<Self>;

pub fn phys_addr(&self) -> PhysAddr;
pub fn pfn(&self) -> usize;
pub fn page_count(&self) -> usize;
pub fn size(&self) -> usize;

pub fn leak(self) -> PhysAddr;
pub fn into_raw(self) -> PhysAddr;
```

- `alloc(pages)`：`pages == 0` 返回 `None`；页数经 `checked_next_power_of_two()` 向上取整（溢出返回 `None`）；若最终页数为 1 且 `FRAME_CACHE` 有缓存页则优先弹出，否则调用 `mm::alloc_pages(pages)`。
- `alloc_zeroed(pages)`：先 `alloc`，再对每页用 `core::ptr::write_bytes(..., 0, PAGE_SIZE)` 清零；清零在 `unsafe` 中进行，前提为“帧刚分配且尚未发布”（不持有内容页帧锁）。
- `phys_addr`：首页物理地址；`pfn`：`base / PAGE_SIZE`；`page_count`：2 的幂页数；`size`：`pages * PAGE_SIZE`。
- `leak(self)`：`core::mem::forget(self)` 并返回 `base`，调用者负责后续恰好归还一次；`into_raw` 为 `leak` 的别名。
- `Drop`：若 `pages == 1` 且 `FRAME_CACHE.put(base)` 成功则直接缓存，否则 `mm::free_pages(base, pages)`。

## 不变量

- 页数始终为 2 的幂，`base` 按 `pages * PAGE_SIZE` 对齐（由 buddy 分配器保证），`pages >= 1`。
- 同一物理帧区间仅由一个未 `leak` 的 `FrameTracker` 拥有。
- `leak`/`into_raw` 后不得再次释放；重复释放由 `!Clone`/移动语义与调用者约束排除。

## 信任边界与 `unsafe`

- `alloc_zeroed` 通过物理地址裸指针直接清零，依赖物理帧在内核直接映射范围内；清零对象的独占所有权由“刚分配未发布”保证。
- buddy 元数据布局与 `FRAMES` 锁为 `ostd::mm` 与 `buddy_system_allocator` 的信任边界。

## 零成本

- 单页分配命中帧缓存时不进入 buddy 分配器；无每帧元数据分配；`FrameTracker` 为两个机器字，移动零拷贝。
