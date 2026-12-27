# `ostd::alloc`

源码：`ostd/src/alloc.rs`。

内核堆分配器封装：在 `.bss` 中提供固定大小、4096 字节对齐的静态堆，内部委托 `buddy_system_allocator::LockedHeap<32>`。

## 常量

```rust
pub const HEAP_SIZE: usize = HEAP_MB * 1024 * 1024;
```

- `HEAP_MB` 为私有常量，读取编译期环境变量 `SPARKLE_HEAP_MB`（默认 48），经 `crate::config::parse_usize` 解析；LoongArch 下 48 MiB 堆末尾仍位于 `0x04000000` 低内存页池起点之前。
- `HEAP_ORDER: usize = 32` 为私有常量，作为 `LockedHeap` 的阶数参数。

## 类型

```rust
/// 由内核二进制注册为 `#[global_allocator]` 的分配器 facade。
pub struct KernelAllocator;
```

- 零大小、无字段；唯一公开用途是实现 `core::alloc::GlobalAlloc`。
- `unsafe impl GlobalAlloc for KernelAllocator` 实现 `alloc`、`dealloc`、`alloc_zeroed`、`realloc`，均转发到内部 `LockedHeap<32>`。

## 函数

```rust
/// 初始化静态堆；可重复调用。
pub fn init();
```

- 首次访问 `spin::Lazy<LockedHeap<HEAP_ORDER>>` 时以静态 `HEAP`（`#[repr(align(4096))]`）为基址、长度为 `HEAP_SIZE` 初始化；后续调用为空操作。

## 内部项

```rust
static mut HEAP: HeapStorage = HeapStorage([0; HEAP_SIZE]);
static HEAP_ALLOCATOR: spin::Lazy<LockedHeap<HEAP_ORDER>>;
fn allocator() -> &'static LockedHeap<HEAP_ORDER>;
```

## 不变量与约束

- 必须在任何堆分配前至少调用一次 `init()`；未初始化时 `LockedHeap` 为空，分配返回空指针。
- 堆区间是编译进内核镜像的静态 `.bss`，不与物理页帧池或 MMIO 重叠；`HEAP_SIZE` 在编译期确定，不支持运行时扩容。
- `GlobalAlloc` 分配失败返回 null，由 `alloc::alloc::handle_alloc_error` 处理。
- 分配器内部以锁保护元数据，分配/释放不可在硬中断上下文或持锁阻塞路径中调用。

## 信任边界

- `unsafe` 仅用于 `GlobalAlloc` 契约转发与 `HEAP` 指针初始化；堆内存布局由 `buddy_system_allocator` 维护。
- 不变量：`HEAP` 静态存储生命周期覆盖全部内核运行期；`spin::Lazy` 保证初始化只执行一次。
