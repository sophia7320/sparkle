# `virtio::net`

源码：`virtio/src/net.rs`（队列布局常量与 `DescFlags` 见 `queue.md`）。

最小 virtio-net 设备基础：特性协商、接收/发送队列配置、轮询模式的分组提交与描述符回收；设备所有权内的分组缓冲仅经闭包借用给调用方。

## 常量与特性

```rust
pub const DEVICE_TYPE_NET: u32 = 1;      // virtio 设备类型 ID
pub const MAC_SIZE: usize = 6;           // 设备配置空间中的 MAC 长度
pub const MAX_PACKET_SIZE: usize = 1536; // 最大分组负载（不含 virtio-net 头）
pub const RX_BUFFER_COUNT: usize = 4;    // 驱动拥有的接收缓冲数
pub const TX_BUFFER_COUNT: usize = 4;    // 驱动拥有的发送缓冲数

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct NetFeatures: u64 {
        const MAC = 1 << 5;
        const STATUS = 1 << 16;
        const VERSION_1 = 1 << 32;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    InvalidArgument, // transmit 的 fill 返回 0 或大于 MAX_PACKET_SIZE
    QueueFull,       // 所有发送缓冲仍由设备持有
    Io,              // 队列因 used ring 协议违规被毒化
}
```

内部常量：`RECEIVE_QUEUE = 0`、`TRANSMIT_QUEUE = 1`；`NET_HEADER_LEN_LEGACY = 10`、`NET_HEADER_LEN_MODERN = 12`；`PACKET_BUFFER_SIZE = 12 + 1536 = 1548`；`PACKET_BUFFER_ALIGN = 16`；编译期断言 `RX_BUFFER_COUNT <= QUEUE_SIZE`、`TX_BUFFER_COUNT <= QUEUE_SIZE`。

内部协商函数：

```rust
pub(crate) fn negotiate_features(device_features: u64, modern: bool) -> Option<u64>;
pub(crate) fn decode_mac(lo: u32, hi: u32) -> [u8; MAC_SIZE];
```

- `negotiate_features`：modern 且设备未提供 `VERSION_1` 返回 `None`；驱动特性为 `device & (MAC | STATUS)`，modern 再并入 `VERSION_1`。
- `decode_mac`：从两个小端设备配置字解码 6 字节 MAC（前 4 字节来自 `lo`，后 2 字节来自 `hi` 的最低两字节）。

## `PacketIo` trait

```rust
/// 基于闭包的 virtio-net 分组缓冲交接。
///
/// 设备拥有每个 DMA 分组缓冲，仅在闭包内把分组字节借给调用方。
/// 排队的接收缓冲与发送分组在 `flush` 时对设备可见。
/// 所有操作均为轮询、非阻塞；队列毒化时以 `NetError` 失败。
pub trait PacketIo {
    /// 让 `fill` 在一个清零的 `MAX_PACKET_SIZE` staging 缓冲中写入一个分组并返回长度。
    /// 长度须在 `1..=MAX_PACKET_SIZE`，否则返回 `InvalidArgument` 且不排队。
    /// 调用前先回收完成的发送描述符；无空闲缓冲时不调用 `fill` 并返回 `QueueFull`。
    /// 分组带清零的 virtio-net 头入队，并在 `flush` 时通告设备。
    fn transmit<F>(&mut self, fill: F) -> Result<(), NetError>
    where
        F: FnOnce(&mut [u8]) -> usize;

    /// 轮询接收 used ring，把每个完成的分组（去掉 virtio-net 头）交给 `handle`，
    /// 返回投递的分组数。每个切片至多 `MAX_PACKET_SIZE` 字节，仅在该调用期间有效；
    /// 已消费的接收缓冲随后可由 `refill_rx` 复用。
    fn receive<F>(&mut self, handle: F) -> Result<usize, NetError>
    where
        F: FnMut(&[u8]);

    /// 把所有可复用接收缓冲发布到接收 avail ring，返回发布数量。
    /// 发布的缓冲在 `flush` 时通告设备；毒化队列返回 `Io` 且不发布缓冲。
    fn refill_rx(&mut self) -> Result<usize, NetError>;

    /// 回收完成的发送描述符，返回释放的缓冲数。
    /// 毒化队列返回 `Io` 且不回收缓冲。
    fn reclaim_tx(&mut self) -> Result<usize, NetError>;

    /// 通告设备自上次 flush 以来有新 avail 条目的接收/发送队列；毒化队列不通告。
    fn flush(&mut self);
}
```

不变量：

- `transmit` 在 `fill` 调用前先执行 `reclaim_tx` 语义并检查空闲发送槽；无效长度不占用槽。
- `receive` 每个完成分组使用栈上 `[u8; MAX_PACKET_SIZE]` staging 缓冲从设备缓冲复制后传给回调，回调不能持有切片；消费后对应接收缓冲标记为可复用（需 `refill_rx` 重新发布）。
- 队列毒化：used ring 出现索引跳变（pending 超过 `QUEUE_SIZE`）、used id 越界或对应缓冲不处于在途/已发布状态、接收长度小于头长度或超过描述符长度时，队列进入毒化（清除 `pending_notify`），后续操作返回 `Err(NetError::Io)`；毒化不恢复。
- 无超时机制：net 队列仅轮询，不忙等设备完成。

## `VirtioNet<T: Transport>`

```rust
pub struct VirtioNet<T: Transport> {
    transport: T,
    rx: RxQueue<T::Buffer>, // 接收环 + 4 个接收分组缓冲池
    tx: TxQueue<T::Buffer>, // 发送环 + 4 个发送分组缓冲池
    mac: Option<[u8; MAC_SIZE]>,
    hdr_len: usize,         // modern 12 字节 / legacy 10 字节
}
```

内部队列结构：

```rust
struct NetQueue<B: DmaBuffer> {
    buf: B,                 // 8 KiB 队列区域
    avail_idx: u16,
    last_used_idx: u16,
    pending_notify: bool,   // 自上次 flush 后有新 avail 条目
    poisoned: bool,         // 协议违规终态
}

struct RxQueue<B: DmaBuffer> {
    ring: NetQueue<B>,
    pool: B,                        // RX_BUFFER_COUNT * 1548 字节
    posted: [bool; RX_BUFFER_COUNT],
}

struct TxQueue<B: DmaBuffer> {
    ring: NetQueue<B>,
    pool: B,                        // TX_BUFFER_COUNT * 1548 字节
    in_flight: [bool; TX_BUFFER_COUNT],
}
```

### 方法

```rust
impl<T: Transport> VirtioNet<T> {
    pub fn new(mut transport: T) -> Option<Self>;
    pub fn mac_address(&self) -> Option<[u8; MAC_SIZE]>;
}
```

#### `new`

初始化步骤（任一失败返回 `None`）：
1. `transport.reset()`；轮询 `status() == 0`（`0..RESET_TIMEOUT`）。
2. 状态 `ACKNOWLEDGE | DRIVER`。
3. `negotiate_features(device_features, modern)?` 并写驱动特性；modern 时置 `FEATURES_OK` 并回读确认。
4. 配置队列 0（接收）与队列 1（发送），各分配 8 KiB 页对齐环缓冲，`queue_max_size(index) >= 16`，`setup_queue(index, 16, base, base + 256, base + 4096)`。
5. 分配接收/发送缓冲池：各 `4 * 1548` 字节、按 16 字节对齐。
6. 状态加 `DRIVER_OK`（legacy 为 `ACKNOWLEDGE|DRIVER|DRIVER_OK`）。
7. 若驱动特性含 `MAC`，从设备配置偏移 0/4 读取并解码 MAC；否则 `None`。
8. `hdr_len = 12`（modern）或 `10`（legacy）。
9. 初始 `refill_rx()` 与 `flush()` 后返回。

#### `mac_address`

设备提供 `NetFeatures::MAC` 时返回 MAC，否则 `None`。

### `impl<T: Transport> PacketIo for VirtioNet<T>`

- `transmit(fill)`：先 `tx.reclaim()?`；无空闲槽返回 `QueueFull`（不调用 `fill`）；在栈上清零 staging 缓冲调用 `fill`；长度不在 `1..=MAX_PACKET_SIZE` 返回 `InvalidArgument`；写入发送池槽（清零的 `hdr_len` 字节头 + 分组负载），写描述符（读方向，无 `WRITE` 标志）、`post` 到 avail ring 并标记 `in_flight`。
- `receive(handle)`：轮询 `rx.ring.next_used()`；对每个条目校验 `id < RX_BUFFER_COUNT`、`posted[id]`、`hdr_len <= len <= hdr_len + MAX_PACKET_SIZE`，否则毒化并返回 `Io`；从池偏移 `id * PACKET_BUFFER_SIZE + hdr_len` 复制负载到 staging 后调用 `handle(&staging[..packet_len])`；清除 `posted[id]`。
- `refill_rx()`：先检查毒化；对每个未发布槽写接收描述符（`WRITE` 标志，长度 `hdr_len + MAX_PACKET_SIZE`，地址 `pool_phys + id * PACKET_BUFFER_SIZE`），`post` 到 avail ring，标记 `posted`；返回发布数量。
- `reclaim_tx()`：`tx.reclaim()`；对每个 used 条目校验 `id < TX_BUFFER_COUNT` 且 `in_flight[id]`，否则毒化并返回 `Io`；清除 `in_flight[id]` 并计数。
- `flush()`：若 `rx.ring.pending_notify` 且未毒化则 `transport.notify(0)`；若 `tx.ring.pending_notify` 且未毒化则 `transport.notify(1)`；随后清除标志。

## 不变量、毒化与信任边界

- 每个分组占一个描述符，无链式描述符/合并接收缓冲；仅协商 `MAC`、`STATUS` 与（modern）`VERSION_1`，不协商 checksum offload、GSO、multiqueue、mergeable RX。
- 设备拥有全部 DMA 分组缓冲；发送缓冲在 `notify` 后由设备读取直至 used 回收；接收缓冲在 `post` 后由设备写入直至 `next_used` 消费。CPU 只在持有对应槽位状态时访问缓冲（`TxQueue::submit` 在 `in_flight` 置位前写入；`RxQueue::receive` 在清除 `posted` 前读取）。
- 毒化条件（`NetQueue::next_used` 与上层校验）：used ring pending 数超过 `QUEUE_SIZE`、used entry `id`/`len` 无法转换或 `id >= QUEUE_SIZE`、接收 `id`/`len` 不匹配已发布缓冲、发送 `id` 不在途。任一条件置 `poisoned = true` 并清 `pending_notify`，之后 `transmit`/`receive`/`refill_rx`/`reclaim_tx` 返回 `Err(NetError::Io)`，`flush` 不通告设备；毒化不可恢复。
- 内存序：`NetQueue::post` 在写 `avail.ring[slot]` 后、写 `avail.idx` 前 `fence`，写 `avail.idx` 后再 `fence`；`next_used` 读取 used 前 `fence`。
- 信任边界：设备写回的 used ring 与分组内容、DMA 可见性；接收头长度按 modern/legacy 假定固定（不解析 flags/num_buffers 等可变头字段）；设备可能在毒化后继续写入已被放弃的缓冲，此期间 CPU 不再访问它们。
- 零成本：固定缓冲池与栈上 staging 缓冲（最大 1536 字节），无每包堆分配；设备 trait 静态分派；每次操作轮询检查 used ring，不睡眠。
