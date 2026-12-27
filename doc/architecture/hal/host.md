# host 目标与链接脚本

[架构总览](../README.md) / [HAL](README.md) / host 与链接脚本

## 主机回退桩

`ostd/src/hal/host/mod.rs`、`paging_stub.rs` 与 `trap_stub.rs` 为非裸机目标（如主机 `cargo check`）提供编译期回退：

- `USER_MODE_SUPPORTED = false`。
- `ram_range()` 返回 `(0, 0)`。
- 页表操作返回失败或 `None`。
- `RT_SIGFRAME_SIZE = 0`，`SIGRETURN_TRAMPOLINE_BYTES` 为空。
- host 目标不用于实际运行，不提供真实中断、设备或用户态进入。

接口见 [ostd/hal/host.md](../../interface/ostd/hal/host.md)。

## 链接脚本

链接脚本位于 `ostd/src/hal/linker/`：

| 文件 | 架构 |
| --- | --- |
| `riscv64.ld` | riscv64 |
| `loongarch64.ld` | loongarch64 |

共同布局：

- 保留 `.text.entry` 入口段，入口符号位于 `_start`。
- 节顺序覆盖 `.text`、`.rodata`、`.data`、`.bss`。
- 定义 64 KiB `.stack` 与符号 `__stack_top`、`__bss_start`、`__bss_end`。
- 实际加载地址与页表/内存图见 [riscv64.md](riscv64.md)、[loongarch64.md](loongarch64.md) 与 [启动流程](../boot.md)。
