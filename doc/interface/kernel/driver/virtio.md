# `kernel::driver::virtio`

源文件：`driver/mod.rs`、`driver/virtio/mod.rs`、`driver/virtio/mmio.rs`、`driver/virtio/pci.rs`。驱动建立在 `ostd::dma::DmaBuffer`、`ostd::mmio::MmioRegion` 与 `ostd::hal` 的 MMIO/PCI 平台描述之上；`virtio` crate 提供独立的协议/队列/块/网络实现与 `Transport`/`DmaBuffer` trait，不依赖 `ostd`。

## 模块导出

```rust
// driver/mod.rs
pub mod virtio;
pub use virtio::{
    BlockError, MAX_PACKET_SIZE, NetError, PacketIo, RX_BUFFER_COUNT, SECTOR_SIZE, TX_BUFFER_COUNT,
    VirtioBlk, VirtioNet, probe_block, probe_net,
};

// driver/virtio/mod.rs 重导出
pub use virtio::{
    BlockError, MAX_PACKET_SIZE, NetError, PacketIo, RX_BUFFER_COUNT, SECTOR_SIZE, TX_BUFFER_COUNT,
};
```

### 类型与函数

```rust
/// 适配 ostd::dma::DmaBuffer 为 virtio::DmaBuffer。
pub struct DmaBuffer(ostd::dma::DmaBuffer); // 字段私有；!Clone

impl DmaBuffer {
    fn alloc(size: usize, align: usize) -> Option<Self>; // 私有
}

pub type VirtioBlk = virtio::VirtioBlk<DeviceTransport>;
pub type VirtioNet = virtio::VirtioNet<DeviceTransport>;

pub struct DeviceTransport(DeviceTransportInner); // 字段私有

pub fn probe_block() -> Option<VirtioBlk>;
pub fn probe_net() -> Option<VirtioNet>;
```

- `DmaBuffer` 实现 `virtio::DmaBuffer`：`phys_addr(&self) -> u64`（`ostd` `PhysAddr::as_usize() as u64`）、`len(&self) -> usize`、`read_u8/u16/u32/u64(&self, offset: usize)`、`write_u8/u16/u32/u64(&mut self, offset: usize, value)`、`copy_to_slice(&self, offset: usize, dst: &mut [u8])`、`copy_from_slice(&mut self, offset: usize, src: &[u8])`、`fence(&self) { crate::hal::fence(); }`。所有方法转发到内部 `ostd::dma::DmaBuffer`，不暴露页帧或裸切片接口。
- `DeviceTransportInner` 为私有枚举：`Mmio(mmio::MmioTransport)`、`Pci(pci::PciTransport)`；`DeviceTransport` 实现 `virtio::Transport`，`type Buffer = DmaBuffer`。每个 trait 方法按枚举变体静态 `match` 转发，无动态分发。
- `probe_transport(mmio_device_id: u32, pci_device_ids: &[u16]) -> Option<DeviceTransport>`（私有）：先调用 `mmio::MmioTransport::probe(mmio_device_id)`，失败再调用 `pci::PciTransport::probe(pci_device_ids)`。
- `probe_block()`：以 `mmio_device_id = 2`、PCI 设备 ID `&[0x1001, 0x1042]` 探测，成功则调用 `virtio::VirtioBlk::new(transport)`，失败返回 `None`。
- `probe_net()`：以 `virtio::DEVICE_TYPE_NET`（`1`）、PCI 设备 ID `&[0x1000, 0x1041]` 探测，成功则调用 `virtio::VirtioNet::new(transport)`，失败返回 `None`。

## `virtio::Transport` 与 `virtio::DmaBuffer` 契约

```rust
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
    fn fence(&self);
}

pub trait Transport {
    type Buffer: DmaBuffer;
    fn alloc_buffer(&self, size: usize, align: usize) -> Option<Self::Buffer>;
    fn is_modern(&self) -> bool;
    fn reset(&mut self);
    fn status(&self) -> u8;
    fn set_status(&mut self, status: u8);
    fn device_features(&self) -> u64;
    fn set_driver_features(&mut self, features: u64);
    fn queue_max_size(&mut self, queue: u16) -> u16;
    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: u64,
        avail_phys: u64,
        used_phys: u64,
    );
    fn notify(&mut self, queue: u16);
    fn read_device_config_u32(&self, offset: usize) -> u32;
}
```

`setup_queue` 的队列内存布局为 8 KiB 页对齐区域：desc @0、avail @256、used @4096；legacy MMIO 下写入 `QueueAlign=4096`，`desc_phys` 为区域基址，其余地址被忽略。

### `virtio::VirtioBlk<T: Transport>`（队列与块设备）

```rust
pub enum BlockError { InvalidArgument, OutOfRange, Io, Timeout }
pub const SECTOR_SIZE: usize = 512;

pub struct VirtioBlk<T: Transport> { /* 私有字段：transport, queue, request, capacity */ }

impl<T: Transport> VirtioBlk<T> {
    pub fn new(mut transport: T) -> Option<Self>;
    pub fn capacity_sectors(&self) -> u64;
    pub fn read_sectors(&mut self, sector: u64, buf: &mut [u8]) -> Result<(), BlockError>;
    pub fn write_sectors(&mut self, sector: u64, buf: &[u8]) -> Result<(), BlockError>;
}
```

- `new` 复位设备并轮询状态，协商 modern `VERSION_1` 特性，分配 8 KiB 队列区域与 `512 + MAX_REQUEST_BYTES + 1` 字节请求区域，配置 queue 0，读取 64 位容量（两个 u32 设备配置字）。
- 队列为单在途请求状态机：`Idle -> InFlight -> Idle`；超时、used ring 跳变或请求 ID 不匹配进入 `Poisoned`，此后 `read_sectors`/`write_sectors` 返回 `BlockError::Io`，不重用队列或请求缓冲。
- 请求校验：`buf.len()==0` 成功；否则要求长度为 512 的整数倍且 `<= MAX_REQUEST_BYTES`（16 KiB），并检查 `sector + count <= capacity`；超界返回 `InvalidArgument`/`OutOfRange`。内部请求布局：头 16 字节（type、reserved、sector 8 字节）、数据偏移 512、状态字节偏移 `512 + MAX_REQUEST_BYTES`（16896），请求缓冲区大小 `512 + MAX_REQUEST_BYTES + 1`。
- 内核 `fs::ext4::mount` 通过 `read_sectors` 读取磁盘；当前只读使用 `VirtioBlk`，不写盘。

### `virtio::VirtioNet<T: Transport>`（网络设备基础与探测）

```rust
pub const DEVICE_TYPE_NET: u32 = 1;
pub const MAC_SIZE: usize = 6;
pub const MAX_PACKET_SIZE: usize = 1536;
pub const RX_BUFFER_COUNT: usize = 4;
pub const TX_BUFFER_COUNT: usize = 4;
// bitflags! 生成的 u64 位标志结构体（常量 MAC=1<<5, STATUS=1<<16, VERSION_1=1<<32）
pub struct NetFeatures;
pub enum NetError { InvalidArgument, QueueFull, Io }

pub trait PacketIo {
    fn transmit<F>(&mut self, fill: F) -> Result<(), NetError> where F: FnOnce(&mut [u8]) -> usize;
    fn receive<F>(&mut self, handle: F) -> Result<usize, NetError> where F: FnMut(&[u8]);
    fn refill_rx(&mut self) -> Result<usize, NetError>;
    fn reclaim_tx(&mut self) -> Result<usize, NetError>;
    fn flush(&mut self);
}

pub struct VirtioNet<T: Transport> { /* 私有字段：transport, rx, tx, mac, hdr_len */ }
impl<T: Transport> VirtioNet<T> {
    pub fn new(mut transport: T) -> Option<Self>;
    pub fn mac_address(&self) -> Option<[u8; MAC_SIZE]>;
}
impl<T: Transport> PacketIo for VirtioNet<T> { /* ... */ }
```

- `VirtioNet::new` 复位并协商 `MAC`/`STATUS`（modern 追加 `VERSION_1`），配置 queue 0（接收）与 queue 1（发送），分配 4 个接收与 4 个发送包缓冲，读取 MAC，预填充接收队列并 flush；任一步失败返回 `None`。
- `PacketIo` 采用闭包借出 staging/接收缓冲：`transmit` 要求 `fill` 返回 `1..=MAX_PACKET_SIZE`，队列满返回 `QueueFull`；`receive` 按 used ring 交付无 virtio-net 头的包切片；队列协议违例进入 poisoned，后续操作返回 `NetError::Io`。`driver::probe_net` 只构造该对象，当前 `kernel::net` 的 loopback 栈不调用 `PacketIo`。

## `driver::virtio::mmio`（私有实现）

```rust
pub(crate) struct MmioTransport {
    region: MmioRegion, // 私有，独占 MMIO 访问区域
    modern: bool,       // version == 2
}

impl MmioTransport {
    pub(crate) fn probe(device_id: u32) -> Option<Self>;
}
impl Transport for MmioTransport { type Buffer = DmaBuffer; /* ... */ }
```

- `probe` 遍历 `crate::hal::virtio_mmio_slots()` 的 `(base, len)`（riscv64 为 8 个 4 KiB 槽；loongarch64 为空，走 PCI）：构造 `MmioRegion::new(base, len)`，检查 magic `0x7472_6976` @`0x000`、version `1|2` @`0x004`、device_id @`0x008`；legacy（version 1）将 guest page size 4096 写入 `0x028`。返回第一个匹配设备。
- 寄存器访问：status `0x070`（8 位）；device features `0x010`/`0x014`（modern 分两个 32 位字，legacy 单字）；driver features `0x020`/`0x024`；queue select `0x030`、queue max size `0x034`、queue size `0x038`；modern queue desc/avail/used 物理地址 `0x080..0x0a4` 与 queue ready `0x044`；legacy queue PFN `0x040`（`desc_phys >> 12`）、queue align `0x03c=4096`；notify `0x050`；device config `0x100 + offset`。
- `device_features`/`set_driver_features` 在 modern 下使用高/低 32 位选择寄存器；`setup_queue` 对 modern 配置三地址与 ready，对 legacy 仅配置 PFN 与 align；`notify` 写 queue 索引；`read_device_config_u32` 读 `0x100+offset`。所有 MMIO 访问经 `MmioRegion` 的 volatile 封装。

## `driver::virtio::pci`（私有实现）

```rust
pub(crate) struct PciTransport {
    common: MmioRegion, // 私有，common cfg
    notify: MmioRegion, // 私有，notify cfg
    device: MmioRegion, // 私有，device cfg
    notify_multiplier: u32, // 私有
}

impl PciTransport {
    pub(crate) fn probe(device_ids: &[u16]) -> Option<Self>;
    // fn find_device(ecam: &MmioRegion, device_ids: &[u16]) -> Option<usize>; // 私有
}
impl Transport for PciTransport { type Buffer = DmaBuffer; /* ... */ }
```

- `probe` 获取 `crate::hal::pci_ecam()?` 与 `pci_mmio_window()?`；扫描 ECAM 的 32 设备 × 8 功能：读取 vendor/device ID，匹配 `vendor == 0x1af4` 且 device 在 `device_ids` 中。
- 对匹配设备配置 BAR4 64 位基址：临时禁用 MEMORY_SPACE、写入全 1 读取 BAR 大小（要求 size `>= 0x4000` 且不超出 MMIO 窗口），写入窗口基址并置位 `MEMORY_SPACE | BUS_MASTER`。
- 遍历 PCI capabilities（最多 48 项，cap id `0x09` vendor-specific，BAR 必须为 4）：`cfg_type=1` 为 common、`2` 为 notify（同时读取 notify multiplier @+16）、`4` 为 device；各自用 `MmioRegion::new(win_base + offset, length)` 建立独占区域。三者缺一返回 `None`。
- 寄存器方法：`is_modern()` 恒为 `true`；reset/status 在 common `0x14`；device features @ `0x00`/`0x04`；driver features @ `0x08`/`0x0c`；`queue_max_size` 写 queue_select `0x16` 后读 queue_size `0x18`；`setup_queue` 写 queue_select `0x16`、queue_size `0x18`、desc/driver/device 地址 `0x20`/`0x28`/`0x30`（均 64 位）、queue_enable `0x1c`；notify 先写 queue_select `0x16`，读 queue notify offset @ `0x1e`，按 `offset * notify_multiplier` 写 `notify` 区域；device config 读 `device` 区域 `offset`。所有访问经 `MmioRegion`。

## 错误与资源约束

- `probe_block`/`probe_net` 无设备或设备初始化失败返回 `None`，不分配持久资源；`DmaBuffer` 由 `ostd::dma::DmaBuffer` 的静态池 bump 分配，不回收（`driver` 不提供归还路径）。
- `MmioRegion` 为独占区域对象；`MmioTransport`/`PciTransport` 持有各自区域，外部不构造同址别名。
- 零成本：`DeviceTransport` 枚举静态单态化分派，`probe_transport` 无堆分配；`virtio` 队列对象在编译期绑定 `T::Buffer`，无 dyn trait 对象或运行时描述符表。
