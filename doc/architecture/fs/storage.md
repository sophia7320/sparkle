# 存储层：virtio-blk 与 EXT4 读取

[架构总览](../README.md) / [文件系统](README.md) / 存储层

## 块设备协议与适配

- `virtio::VirtioBlk<T: Transport>` 通过 `Transport`（MMIO 或 PCI）与 `DmaBuffer` 执行扇区读写。
- 请求校验：长度、对齐、容量与溢出检查；超时队列进入毒化状态，后续 I/O 拒绝复用队列与请求缓冲。
- `kernel::driver::probe_block()`：探测 riscv64 virtio-mmio 槽位，再探测 PCI ECAM 上的 virtio-blk 设备；返回 `VirtioBlk` 或 `BlockError`。
- `kernel::driver::probe_net()`：以相同传输/DMA 适配探测 virtio-net，构造 `VirtioNet`（设备复位、特性协商、收发队列与 MAC 读取）；当前不接入内核网络栈，详见 [network.md](../network.md)。
- 块层只提供块读写语义，不提供回写文件系统的持久化语义。

接口见 [virtio/blk.md](../../interface/virtio/blk.md)、[virtio/transport.md](../../interface/virtio/transport.md)、[virtio/queue.md](../../interface/virtio/queue.md) 与 [kernel/driver/virtio.md](../../interface/kernel/driver/virtio.md)。

## EXT4 只读基础层

- `kernel/src/fs/ext4.rs` 将 `crate::driver::VirtioBlk` 适配为 `ext4_view::Ext4Read`。
- `fs::init()` 以只读方式挂载 `ext4_view::Ext4`；无块设备或挂载失败时记录告警/错误并返回。
- `VirtioReader`：
  - 对齐扇区直接调用 16 KiB virtio-blk 读，读入目标缓冲区，避免 4 KiB 栈中转与请求拆分。
  - 非对齐头尾使用 512 字节栈缓冲处理。
- `ext4-view` 块缓存约 1 MiB（`max_blocks_per_read * 32` 项；4 KiB 块时为 256 项）。
- 写入不回写块设备；所有新增/修改保留在 [Ext4Overlay](vfs.md#ext4overlay) 的内存层。

接口见 [kernel/fs/ext4.md](../../interface/kernel/fs/ext4.md)。

## 块设备测试

- `tests/src/block.rs`：块设备读写、错误路径与越界测试。
- `tests/src/ext4.rs`：EXT4 超级块、根目录与文件读取 smoke 测试。
- `tests/src/lib.rs::run_disk_tests` 根据磁盘超级块魔数自动选择 EXT4 smoke 或块设备正确性测试。
- Makefile 目标：`make check-block-rv`/`check-block-la` 与 `make smoke-block-rv`/`smoke-block-la`；块设备测试不参与普通内核启动，详见 [testing.md](../testing.md) 与 [build.md](../../build.md)。

## 相关接口

- [virtio/lib.md](../../interface/virtio/lib.md)
- [virtio/blk.md](../../interface/virtio/blk.md)
- [virtio/queue.md](../../interface/virtio/queue.md)
- [virtio/transport.md](../../interface/virtio/transport.md)
- [kernel/fs/ext4.md](../../interface/kernel/fs/ext4.md)
- [kernel/driver/virtio.md](../../interface/kernel/driver/virtio.md)
- [known limits](../limits.md)
