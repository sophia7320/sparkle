# `virtio::queue` 与 `virtio::state`（内部）

源码：`virtio/src/queue.rs`、`virtio/src/state.rs`。

crate 内部模块（全部项 `pub(crate)`）：分体 virtqueue 内存布局、块设备单请求队列与队列生命周期状态机。此处记录内部契约，供 `blk.rs`/`net.rs` 与驱动实现对照。

## 队列布局常量

```rust
pub(crate) const QUEUE_SIZE: usize = 16;         // 固定队列长度（描述符数）
pub(crate) const DESC_OFFSET: usize = 0;         // 描述符表偏移
pub(crate) const AVAIL_OFFSET: usize = 256;      // avail ring 偏移
pub(crate) const USED_OFFSET: usize = 4096;      // used ring 偏移
pub(crate) const DESC_SIZE: usize = 16;          // 单个描述符字节数
pub(crate) const AVAIL_FLAGS_OFFSET: usize = 0;
pub(crate) const AVAIL_IDX_OFFSET: usize = 2;
pub(crate) const AVAIL_RING_OFFSET: usize = 4;
pub(crate) const USED_FLAGS_OFFSET: usize = 0;
pub(crate) const USED_IDX_OFFSET: usize = 2;
pub(crate) const USED_RING_OFFSET: usize = 4;
pub(crate) const QUEUE_BUFFER_SIZE: usize = 8192; // desc+avail+used 总区域
pub(crate) const QUEUE_ALIGN: usize = 4096;       // 区域页对齐
```

```rust
bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct DescFlags: u16 {
        const NEXT = 1;
        const WRITE = 2;
    }
}
```

偏移辅助函数：

```rust
pub(crate) fn ring_slot(idx: u16) -> usize;          // idx % QUEUE_SIZE
pub(crate) fn desc_offset(index: usize) -> usize;    // DESC_OFFSET + index * DESC_SIZE
pub(crate) fn avail_ring_offset(slot: usize) -> usize; // AVAIL_OFFSET + AVAIL_RING_OFFSET + slot * 2
pub(crate) fn used_entry_offset(slot: usize) -> usize; // USED_OFFSET + USED_RING_OFFSET + slot * 8
```

## 块队列 `Queue<B: DmaBuffer>`

```rust
pub(crate) struct Queue<B: DmaBuffer> {
    buf: B,              // 8 KiB 队列区域（desc/avail/used）
    avail_idx: u16,      // 下一个 avail ring 槽索引
    last_used_idx: u16,  // 已消费的 used ring 索引
    state: BlkState,     // 生命周期状态
}
```

```rust
impl<B: DmaBuffer> Queue<B> {
    pub(crate) fn new(mut buf: B) -> Option<Self>;
    pub(crate) fn check_ready(&self) -> Result<(), BlockError>;
    pub(crate) fn phys_addr(&self) -> u64;
    pub(crate) fn write_desc(&mut self, index: usize, addr: u64, len: u32, flags: DescFlags, next: u16);
    pub(crate) fn submit(&mut self, head: u16) -> Result<(), BlockError>;
    pub(crate) fn wait_used(&mut self) -> Result<(), BlockError>;
}
```

- `new`：初始化 `avail.flags/idx`（偏移 256/258）与 `used.flags/idx`（偏移 4096/4098）为 0，状态为 `Idle`。
- `check_ready`：仅 `Idle` 返回 `Ok(())`，否则返回 `Err(BlockError::Io)`（在途或已毒化均拒绝新请求）。
- `write_desc`：写 16 字节描述符：`addr: u64` @0、`len: u32` @8、`flags: u16` @12、`next: u16` @14。
- `submit(head)`：状态必须为 `Idle`（`begin`）→ `InFlight`；写 `avail.ring[slot] = head`，`fence`，推进并写 `avail.idx`，`fence`；若状态非 `Idle` 返回 `Err(Io)`。
- `wait_used`：
  - 最多轮询 `1 << 24` 次 `used.idx != last_used_idx`（不匹配时 `spin_loop`）；耗尽则 `finish(Timeout)` 置 `Poisoned`，返回 `Err(Timeout)`。
  - 超时未发生时 `fence` 并读取 `used_idx`；若 `used_idx == last+1` 读取 used entry 的 `id`（偏移 +0）与 `len`（+4），否则 `entry_id = 0`。
  - `classify_used`：`used_idx != last+1` → `Jump`；`entry_id != 0` → `BadId`；否则 `Valid`。
  - `Valid`：推进 `last_used_idx`，`finish(Completed)` → `Idle`，返回 `Ok(())`。
  - `BadId`/`Jump`：推进/同步 `last_used_idx`，`finish(ProtocolViolation)` → `Poisoned`，返回 `Err(Io)`。

## 状态机（`state.rs`）

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlkState { Idle, InFlight, Poisoned }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome { Completed, ProtocolViolation, Timeout }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsedOutcome { Valid, Jump, BadId }

pub(crate) fn begin(state: BlkState) -> Option<BlkState>; // Idle -> Some(InFlight)，其余 None
pub(crate) fn finish(state: BlkState, outcome: Outcome) -> BlkState;
// (InFlight, Completed) -> Idle；其余组合 -> Poisoned
pub(crate) fn classify_used(used_idx: u16, last_used_idx: u16, entry_id: u32) -> UsedOutcome;
pub(crate) fn is_idle(state: BlkState) -> bool;
```

### 毒化规则（终止不变量）

- 超时与协议违规（used ring 索引跳变、used entry id 非本队列请求 id）均为终止状态：队列进入 `Poisoned` 后不再返回 `Idle`，`check_ready` 恒返回 `Err(BlockError::Io)`，后续 I/O 全部被拒绝。
- 超时发生时设备可能仍持有描述符与请求/数据缓冲：队列与请求缓冲不再被复用、重新提交或重新初始化（`VirtioBlk` 的生命周期即缓冲区生命周期）。
- 协议违规时同样毒化，避免在设备已偏离协议后继续复用共享内存。
- 状态转换只在 `&mut self` 下进行（`VirtioBlk` 的 `&mut self` 请求方法），无并发请求。

## 内存序与信任边界

- avail/used 区通过 `DmaBuffer` volatile 读写；发布 `avail.ring` 后、写 `avail.idx` 前调用 `fence`，写 `avail.idx` 后再 `fence`；读取 `used.idx` 前与读取 used entry 前 `fence`，确保设备写回可见。
- 信任边界：设备写回的 `used.idx` 与 used entry 可能越界或偏离协议；`wait_used` 以单请求模型校验 `idx == last+1` 且 `id == 0`，异常进入毒化而非继续复用。
- `wait_used` 为有界忙等（`1 << 24` 次），不睡眠。
