# `virtio::blk`

源码：`virtio/src/blk.rs`（队列与状态机见 `queue.md`）。

单队列、单请求、轮询模式的 virtio 块设备驱动，泛型于 `T: Transport`。

## 常量与错误

```rust
pub const SECTOR_SIZE: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockError {
    InvalidArgument, // 请求长度非 512 倍数或超过 16384 字节
    OutOfRange,      // 请求扇区范围超出设备容量或溢出
    Io,              // 队列非空闲/已毒化、设备状态非 0 或 used ring 协议违规
    Timeout,         // 轮询 used ring 超时（队列随即毒化）
}
```

内部常量：`MAX_REQUEST_BYTES = 16384`（公开导出）、`REQUEST_BUFFER_SIZE = 512 + MAX_REQUEST_BYTES + 1 = 16897`、`REQUEST_ALIGN = 4096`、`HEADER_OFFSET = 0`、`DATA_OFFSET = 512`、`STATUS_OFFSET = 512 + MAX_REQUEST_BYTES = 16896`；`VIRTIO_BLK_T_IN = 0`（读）、`VIRTIO_BLK_T_OUT = 1`（写）；`Features::VERSION_1 = 1 << 32`。

```rust
pub(crate) fn validate_request(sector: u64, len: usize, capacity: u64) -> Result<(), BlockError>;
```

- 请求校验：`len == 0` 返回 `Ok(())`；`len % SECTOR_SIZE != 0 || len > MAX_REQUEST_BYTES` 返回 `Err(InvalidArgument)`；`sector + len / SECTOR_SIZE` 溢出或大于 `capacity` 返回 `Err(OutOfRange)`。

## `VirtioBlk<T: Transport>`

```rust
pub struct VirtioBlk<T: Transport> {
    transport: T,             // 设备传输
    queue: Queue<T::Buffer>,  // 队列 0（16 描述符、8 KiB 区域）
    request: T::Buffer,       // 8 KiB 请求缓冲：header@0, data@512, status@4608
    capacity: u64,            // 容量（512 字节扇区数）
}
```

- 字段私有；非 `Clone`；`&mut self` 请求接口保证单请求串行。
- 自身无锁（`queue`/`request` 由 `&mut self` 独占）；外部若需共享由调用者加锁。

### 方法

```rust
impl<T: Transport> VirtioBlk<T> {
    pub fn new(mut transport: T) -> Option<Self>;
    pub fn capacity_sectors(&self) -> u64;
    pub fn read_sectors(&mut self, sector: u64, buf: &mut [u8]) -> Result<(), BlockError>;
    pub fn write_sectors(&mut self, sector: u64, buf: &[u8]) -> Result<(), BlockError>;
}
```

#### `new`

初始化步骤（任一失败返回 `None`）：
1. `transport.reset()`；轮询 `status() == 0`（`0..RESET_TIMEOUT`，`RESET_TIMEOUT = 1 << 20`）。
2. 状态 `ACKNOWLEDGE | DRIVER`。
3. 读设备特性（仅保留 `VERSION_1` 位）；modern 传输要求设备提供 `VERSION_1`，写驱动特性 `VERSION_1`，置 `FEATURES_OK` 并回读确认；legacy 写驱动特性 0。
4. 分配队列缓冲 `alloc_buffer(8192, 4096)` 并 `Queue::new`；分配请求缓冲 `alloc_buffer(8192, 4096)`。
5. `queue_max_size(0) >= 16`。
6. `setup_queue(0, 16, desc_phys, desc_phys + 256, desc_phys + 4096)`。
7. 状态加 `DRIVER_OK`（legacy 为 `ACKNOWLEDGE|DRIVER|DRIVER_OK`）。
8. 从设备配置偏移 0 与 4 读取两个 u32，组合为 64 位容量（扇区数）。

#### `capacity_sectors`

返回设备容量（512 字节扇区数）。

#### `read_sectors` / `write_sectors`

处理顺序与语义：
1. `queue.check_ready()?`（在途或毒化 → `Err(Io)`）。
2. 请求校验：
   - `buf.len() == 0` 直接返回 `Ok(())`（不进入队列）。
   - `len % 512 != 0 || len > 4096` → `Err(InvalidArgument)`。
   - `sector + len / 512` 溢出或大于 `capacity` → `Err(OutOfRange)`。
3. 读：提交读请求（`VIRTIO_BLK_T_IN`），完成后 `request.copy_to_slice(DATA_OFFSET, buf)`。
   写：`request.copy_from_slice(DATA_OFFSET, buf)` 后提交写请求（`VIRTIO_BLK_T_OUT`）。
4. 请求布局：3 描述符链（0: header 16B `NEXT`；1: data `len` 字节，读请求 `NEXT|WRITE`、写请求 `NEXT`；2: status 1B `WRITE`）。header 写入 `type: u32`、保留 `0: u32`、`sector: u64`；status 初始写 `0xFF`。
5. 提交后 `transport.notify(0)`，`queue.wait_used()`；状态字节非 0 返回 `Err(Io)`。
6. 超时由 `wait_used` 返回 `Err(Timeout)` 并将队列毒化；协议违规返回 `Err(Io)` 并毒化；此后所有请求返回 `Err(Io)`，队列与请求缓冲不再复用。

## 不变量与安全

- 所有队列/请求缓冲访问经 `DmaBuffer` volatile 与 `copy_*` 方法，不向调用方暴露 DMA 切片。
- 单请求在途：`&mut self` 与 `BlkState` 保证同一时刻至多一个未完成请求；超时/协议违规为终止状态（见 `queue.md`）。
- `read_sectors`/`write_sectors` 的调用方缓冲与 DMA 缓冲之间仅逐字节复制；DMA 内数据不跨调用保留（除设备在已毒化后仍可能写入已放弃的请求缓冲，此时缓冲不再被 CPU 访问或复用）。
- 信任边界：设备 status 字节、used ring 写回、MMIO/PCI 传输行为；`copy_*_slice` 的越界由传输实现 panic 检查，驱动按固定偏移布局访问（最大 `STATUS_OFFSET + 1 = 4609 <= 8192`）。

## 零成本

- 请求缓冲固定大小、复用单缓冲；无每请求堆分配；队列与请求元数据位于 `VirtioBlk` 内，热路径为 volatile 读写与一次有界轮询。
