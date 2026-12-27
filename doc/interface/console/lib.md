# `sparkle-console`

源码：`console/src/lib.rs`、`console/Cargo.toml`。

`no_std` 控制台格式化 crate：基于 `ostd::hal` 的原始字节写入提供格式化输出与 `print!`/`println!` 宏，供内核与测试使用。

## 函数

```rust
/// 通过 `ostd::hal::console_write` 输出格式化文本。
pub fn write_fmt(args: fmt::Arguments<'_>);
```

- 内部 `Writer` 实现 `core::fmt::Write`（`use core::fmt::{self, Write};`）：`write_str` 调用 `hal::console_write(s)` 并返回 `Ok(())`；格式化错误被忽略（`let _ = Writer.write_fmt(args)`）。
- 依赖：`ostd::hal::console_write`。

## 宏

```rust
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{ $crate::write_fmt(format_args!($($arg)*)); }};
}

#[macro_export]
macro_rules! println {
    () => {{ $crate::print!("\n"); }};
    ($($arg:tt)*) => {{ $crate::print!($($arg)*); $crate::print!("\n"); }};
}
```

- 宏调用 `format_args!`（不分配堆内存，借用格式化参数），经 `$crate::write_fmt` 输出；`println!` 追加换行。

## 约束与信任边界

- 输出无锁：串口写入由 HAL 按架构轮询 UART TX 状态后逐字节写出（riscv64 `UART0 = 0x1000_0000`，loongarch64 `UART0 = 0x1fe0_01e0`）；多 hart/中断并发输出可能交错，调用者需自行串行化。
- 格式化实现不进行堆分配；写入在 UART 满时忙等。
- 信任边界：`ostd::hal::console_write` 的串口 MMIO 访问（HAL 内部 `unsafe`）。
