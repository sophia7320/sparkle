# `kernel::logging`

## 公开函数

```rust
pub fn init()
```

- 将私有 `static LOGGER: KernelLogger` 注册为 `log` 全局日志器（忽略 `log::set_logger` 的返回值，重复调用不 panic），并设置 `log::set_max_level(LevelFilter::Info)`。
- `KernelLogger` 实现 `log::Log`：`enabled(metadata)` 比较 `metadata.level() <= log::max_level()`；`log(record)` 在启用时通过私有 `ConsoleWriter`（实现 `core::fmt::Write`）格式化输出 `[LEVEL] message\n`，`ConsoleWriter::write_str` 调用 `crate::hal::console_write(s)`；`flush()` 为空操作。
- 依赖：`log`、`crate::hal::console_write`（`ostd::hal` 的 16550 串口输出）。
- 零成本说明：日志器为静态零大小/无堆分配的 trait 实现；仅日志路径格式化字符串，不参与热路径。
