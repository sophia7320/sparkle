# `ostd::dma`

源码：`ostd/src/dma.rs`。

静态、identity-mapped DMA 池及 `DmaBuffer`：以 bump 分配方式从 64 KiB（默认）静态池分配页对齐缓冲区，不回收内存；CPU 访问只经 volatile 类型化读写与逐字节复制，不暴露 `&[u8]`/`&mut [u8]` 或裸指针。

## 常量与内部项

```rust
pub(crate) const POOL_SIZE: usize = DMA_POOL_KB * 1024; // 默认 64 KiB，由 SPARKLE_DMA_POOL_KB 配置
#[repr(align(4096))]
struct Pool([u8; POOL_SIZE]);
static mut POOL: Pool;
static mut NEXT: usize;
pub(crate) fn alloc_layout(offset: usize, size: usize, align: usize) -> Option<(usize, usize)>;
```

- `alloc_layout` 计算对齐后的 `(aligned_offset, end_offset)`：`align == 0` 或非 2 的幂、地址加溢出或 `end > POOL_SIZE` 时返回 `None`。

## `DmaBuffer`

```rust
/// DMA buffer allocated from a static, identity-mapped pool.
pub struct DmaBuffer {
    addr: PhysAddr, // 起始物理地址；私有
    len: usize,     // 有效字节数；私有
}
```

- 非 `Clone`/`Copy`；`Drop` 不归还池内存（bump 分配，无释放路径）。
- 字段私有，不暴露内部帧或可别名切片。

### 方法

```rust
pub fn alloc(size: usize, align: usize) -> Option<Self>;
pub fn phys_addr(&self) -> PhysAddr;
pub fn len(&self) -> usize;

pub fn read_u8(&self, offset: usize) -> u8;
pub fn read_u16(&self, offset: usize) -> u16;
pub fn read_u32(&self, offset: usize) -> u32;
pub fn read_u64(&self, offset: usize) -> u64;

pub fn write_u8(&mut self, offset: usize, value: u8);
pub fn write_u16(&mut self, offset: usize, value: u16);
pub fn write_u32(&mut self, offset: usize, value: u32);
pub fn write_u64(&mut self, offset: usize, value: u64);

pub fn copy_from_slice(&mut self, offset: usize, src: &[u8]);
pub fn copy_to_slice(&self, offset: usize, dst: &mut [u8]);
```

- `alloc(size, align)`：按 `align` 对齐当前 bump 偏移，若 `align` 非 2 的幂/为 0、偏移加溢出或超出池则返回 `None`；成功时推进 `NEXT` 并返回 `DmaBuffer`。缓冲区内容不保证清零。
- `phys_addr()`：返回缓冲区物理基址（静态池 identity-mapped，可直接作为设备 DMA 地址）。
- `read_*`/`write_*`：volatile 访问；`check` 断言 `offset + 宽度 <= len`（越界 panic，消息 `"DMA buffer access out of bounds"`）；`check_aligned` 还断言缓冲区基址与偏移均按访问宽度对齐（失败 panic，消息 `"DMA buffer base must be aligned for typed access"` / `"DMA buffer access must be aligned"`）。
- `copy_from_slice`（主机 → DMA）逐字节调用 `write_u8`，要求 `&mut self`；`copy_to_slice`（DMA → 主机）逐字节调用 `read_u8`，只要求 `&self`；两者越界均 panic。
- 不提供 `sync_for_device`/`sync_for_cpu`：调用者通过 `virtio::Transport` 实现的 `DmaBuffer::fence` 或 HAL 屏障显式排序。

## 不变量与并发规则

- 写路径（`write_*`、`copy_from_slice`）要求 `&mut self`，因此同一缓冲区不可通过安全别名并发写。
- 设备拥有缓冲区（已提交、未完成）期间，调用者不得在 CPU 侧访问该缓冲区；写完成后再提交给设备，设备写回后先做设备→CPU 屏障/volatile 读。
- 缓冲池分配假设单线程顺序调用（`NEXT` 为 `static mut`，模块内以 `unsafe` 访问，未加锁）；多 hart 并发分配 DMA 缓冲区不在当前契约内。
- 池大小固定为编译期常量；分配耗尽返回 `None`，不会回收到池。

## 信任边界与 `unsafe`

- 静态池位于 BSS，由内核直接映射覆盖；设备可读写其物理内存，设备行为与 DMA 可见性属于信任边界。
- `unsafe` 用于 `static mut POOL`/`NEXT` 访问与 volatile 裸指针读写；安全检查（边界、对齐）在进入 `unsafe` 前完成。

## 零成本

- 分配为常数时间 bump 指针运算，无元数据、无锁；读写为单条 volatile 访存，无中间缓冲或拷贝（`copy_*_slice` 仅逐字节转换）。
