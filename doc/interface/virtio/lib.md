# `virtio` crate 根

源码：`virtio/src/lib.rs`、`virtio/Cargo.toml`。

独立、`no_std` 的 virtio 协议/队列/块设备/网络设备基础库：定义 `DmaBuffer` 与 `Transport` trait，不依赖 `ostd`；具体寄存器传输与 DMA 实现由内核驱动提供（依赖方向倒置）。

## 导出

```rust
#![no_std]

mod blk;
mod net;
mod queue;
mod state;
mod transport;

pub use blk::{BlockError, SECTOR_SIZE, VirtioBlk};
pub use net::{
    DEVICE_TYPE_NET, MAC_SIZE, MAX_PACKET_SIZE, NetError, NetFeatures, PacketIo, RX_BUFFER_COUNT,
    TX_BUFFER_COUNT, VirtioNet,
};
pub use transport::{DmaBuffer, Transport};
```

- 依赖：仅 `bitflags`（`default-features = false`）。
- `queue`、`state` 为 crate 内部模块，接口契约见 `queue.md`；`blk`、`net`、`transport` 的公开接口分别见对应文件。

## 安全与零成本

- 本 crate 内部无 `unsafe`：设备共享内存全部通过 `DmaBuffer` 的 volatile 读写与 `copy_from_slice`/`copy_to_slice` 访问，不暴露裸指针或切片别名。
- 设备 trait 静态分派（泛型 `T: Transport`），单队列轮询模式；无堆分配在热路径（`net` 使用固定大小栈上 staging 缓冲）；队列大小与缓冲布局由常量在编译期确定。
