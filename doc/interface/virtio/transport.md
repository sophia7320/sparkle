# `virtio::transport`

源码：`virtio/src/transport.rs`。

硬件无关的 virtio 传输与 DMA 抽象：`DmaBuffer` 表示页对齐、设备可见的 DMA 区域；`Transport` 表示单队列、轮询模式的寄存器级设备接口。

## 内部常量与状态位

```rust
pub(crate) const RESET_TIMEOUT: u32 = 1 << 20;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct DeviceStatus: u8 {
        const ACKNOWLEDGE = 1;
        const DRIVER = 2;
        const DRIVER_OK = 4;
        const FEATURES_OK = 8;
    }
}
```

## `DmaBuffer` trait

```rust
/// 页对齐、设备可见，经 volatile 访问的 DMA 区域。
pub trait DmaBuffer {
    fn phys_addr(&self) -> u64;
    fn len(&self) -> usize;

    fn read_u8(&self, offset: usize) -> u8;
    fn read_u16(&self, offset: usize) -> u16;
    fn read_u32(&self, offset: usize) -> u32;
    fn read_u64(&self, offset: usize) -> u64;

    fn write_u8(&mut self, offset: usize, value: u8);
    fn write_u16(&mut self, offset: usize, value: u16);
    fn write_u32(&mut self, offset: usize, value: u32);
    fn write_u64(&mut self, offset: usize, value: u64);

    fn copy_to_slice(&self, offset: usize, dst: &mut [u8]);
    fn copy_from_slice(&mut self, offset: usize, src: &[u8]);

    /// 排序 CPU 与设备之间的内存访问。
    fn fence(&self);
}
```

方法契约（由实现保证，crate 使用者依赖）：

- `phys_addr`：DMA 区域起始物理地址（设备可见地址）；队列与请求缓冲按给定 `align` 分配，页对齐/对齐要求由 `alloc_buffer` 与 `setup_queue` 约定。
- `read_*`/`write_*`：volatile 访存，带边界检查；`write_*` 要求 `&mut self` 独占写入。
- `copy_from_slice`（主机 → DMA，要求 `&mut self`）与 `copy_to_slice`（DMA → 主机，只读 `&self`）：逐字节访问 DMA 区域，不暴露内部切片或裸指针。
- 不变量：trait 接口不提供 `&[u8]`/`&mut [u8]`/裸指针；所有 DMA 内存访问必须经这些方法，避免 CPU 缓存别名与切片别名。
- `fence`：CPU 写后、设备读前（或设备写后、CPU 读前）的内存序屏障；在 `notify` 与读取 used ring 前调用。

## `Transport` trait

```rust
/// virtio 设备寄存器级接口（单队列、轮询模式）。
pub trait Transport {
    type Buffer: DmaBuffer;

    /// 为队列或请求内存分配 DMA 缓冲区。
    fn alloc_buffer(&self, size: usize, align: usize) -> Option<Self::Buffer>;

    /// 是否使用 modern（v1.0+）接口。
    fn is_modern(&self) -> bool;

    fn reset(&mut self);
    fn status(&self) -> u8;
    fn set_status(&mut self, status: u8);

    fn device_features(&self) -> u64;
    fn set_driver_features(&mut self, features: u64);

    /// 选择 `queue` 并返回其最大支持大小。
    fn queue_max_size(&mut self, queue: u16) -> u16;

    /// 以 desc/avail/used 的物理地址配置队列。
    /// 队列布局为在 8 KiB 页对齐区域中 desc @0、avail @256、used @4096。
    /// legacy MMIO 且 QueueAlign=4096 时，`desc_phys` 为整个区域基址，
    /// 其余地址忽略。
    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: u64,
        avail_phys: u64,
        used_phys: u64,
    );

    fn notify(&mut self, queue: u16);

    /// 读取 32 位设备配置字段（容量按两个 u32 读取）。
    fn read_device_config_u32(&self, offset: usize) -> u32;
}
```

协议约定：

- 设备初始化顺序：`reset` → 轮询 `status() == 0`（最多 `RESET_TIMEOUT` 次）→ `ACKNOWLEDGE|DRIVER` → 特性协商（modern 要求 `VERSION_1`，写 `FEATURES_OK` 并回读确认）→ 分配/配置队列 → `DRIVER_OK`。
- 队列内存布局固定：`desc` 偏移 0、`avail` 偏移 256、`used` 偏移 4096，总大小 8192 字节（`QUEUE_BUFFER_SIZE`），按 4096 对齐（`QUEUE_ALIGN`）；`setup_queue` 的 `desc_phys`/`avail_phys`/`used_phys` 为对应区域的物理地址（分别 `base`、`base+256`、`base+4096`）。
- `Transport` 实现负责 MMIO/PCI 寄存器访问、`DmaBuffer::fence` 的架构内存屏障以及 DMA 可见性。
- 信任边界：MMIO 寄存器行为、设备对物理内存的读写、特性协商响应；驱动对 used ring 索引与描述符 id 做边界/一致性检查（见 `queue.md`、`net.md`）。

## 零成本

- 设备 trait 为静态分派；`DmaBuffer` 方法直接转发 volatile 访问，无中间缓冲；`read_device_config_u32` 按寄存器宽度读取，容量需两次调用。
