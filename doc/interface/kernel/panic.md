# `kernel::panic`

私有模块（`mod panic;`），仅包含全局 panic 处理器：

```rust
#[panic_handler]
fn panic(info: &PanicInfo) -> !
```

- 调用 `log::error!("kernel panic: {info}")` 输出 panic 信息。
- 随后调用 `crate::hal::exit(1)` 主动关机，不进入中断等待循环；即使日志器尚未初始化，`hal::exit(1)` 仍会触发平台关机路径。
- 依赖：`core::panic::PanicInfo`、`log`、`crate::hal::exit`。
