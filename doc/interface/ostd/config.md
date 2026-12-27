# `ostd::config`

源码：`ostd/src/config.rs`。

`config` 是私有模块（`mod config;`），只在 `ostd` 内部作为编译期配置字符串的解析辅助使用，不构成对外公共接口；此处记录其 crate 内部契约。

## 函数（`pub(crate)`）

```rust
pub(crate) const fn parse_usize(bytes: &[u8], default: usize) -> usize
```

- 将 `bytes` 按十进制 ASCII 解析为 `usize`。
- 空输入、任意非数字字节或乘法溢出时返回 `default`；成功时返回解析值。
- 约束：`const fn`，可在 `option_env!` 的常量初始化中使用。

## 使用位置

- `alloc::HEAP_MB`：`SPARKLE_HEAP_MB`，默认 48。
- `dma::DMA_POOL_KB`：`SPARKLE_DMA_POOL_KB`，默认 64。
- `mm::frame::FRAME_CACHE_CAPACITY`：`SPARKLE_FRAME_CACHE_PAGES`，默认 256。
- `hal::FRAME_POOL_MB`：`SPARKLE_FRAME_POOL_MB`，Makefile 默认 256；未设置环境变量时 `ostd/build.rs` 与源码回退 128。

`ostd/build.rs` 未设置对应环境变量时注入默认值（`SPARKLE_FRAME_POOL_MB=128`、`SPARKLE_HEAP_MB=48`、`SPARKLE_FRAME_CACHE_PAGES=256`、`SPARKLE_DMA_POOL_KB=64`）；解析失败时回退默认值，不 panic。
