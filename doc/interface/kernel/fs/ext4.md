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

  `read` 按 512 字节扇区循环读取，块大小 4096：对当前 `abs = start_byte + done` 计算 `sector = abs / 512`、`offset = abs % 512`、`remaining = dst.len() - done`、`take = min(remaining, 4096 - offset)`、`sectors = (offset + take + 511) / 512`；用栈上 `[0u8; 4096]` 调用 `blk.read_sectors(sector, &mut buf[..sectors * 512])`，把 `buf[offset..offset + take]` 复制到 `dst[done..done + take]`；`start_byte + done` 用 `checked_add`，溢出或块读取失败统一映射为私有 `BlockIoError`（`Display` 为 `"block device read failed"`，实现 `core::error::Error`）。要求最终恰好填充 `dst.len()` 字节。
- `mount(blk)` 调用 `ext4_view::Ext4::load(Box::new(VirtioReader { blk }))`；`ext4_view::Ext4` 自身要求动态 `Box<dyn Ext4Read>`，这是内核在挂载路径唯一的动态分配点。
