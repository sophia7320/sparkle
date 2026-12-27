# `kernel::fs::ext4`

源文件：`fs/ext4.rs`。

## 接口

```rust
pub fn mount(blk: VirtioBlk) -> Result<ext4_view::Ext4, ext4_view::Ext4Error>;
```

- 类型 `VirtioBlk = crate::driver::VirtioBlk`（`virtio::VirtioBlk<DeviceTransport>`）。
- 返回只读 `ext4_view::Ext4`；挂载失败返回 `Ext4Error`。
- 实现：私有 `struct VirtioReader { blk: VirtioBlk }` 实现 `ext4_view::Ext4Read`：

```rust
impl Ext4Read for VirtioReader {
    fn read(
        &mut self,
        start_byte: u64,
        dst: &mut [u8],
    ) -> Result<(), Box<dyn core::error::Error + Send + Sync + 'static>>;
}
```

  `read` 按 512 字节扇区循环读取：对当前 `abs = start_byte + done` 计算 `sector = abs / 512`、`offset = abs % 512`、`remaining = dst.len() - done`；当 `offset == 0 && remaining >= 512` 时直接以 `take = min(remaining & !511, virtio::MAX_REQUEST_BYTES)` 调用 `blk.read_sectors(sector, &mut dst[done..done + take])`，避免大块叠栈缓冲区与二次复制；未对齐头部或不足一扇区的尾部使用栈上 `[0u8; 512]` 读取一个扇区并复制 `buf[offset..offset + take]`；`start_byte + done` 用 `checked_add`，溢出或块读取失败统一映射为私有 `BlockIoError`（`Display` 为 `"block device read failed"`，实现 `core::error::Error`）。要求最终恰好填充 `dst.len()` 字节。
- `mount(blk)` 调用 `ext4_view::Ext4::load(Box::new(VirtioReader { blk }))`；`ext4_view::Ext4` 自身要求动态 `Box<dyn Ext4Read>`，这是内核在挂载路径唯一的动态分配点。
