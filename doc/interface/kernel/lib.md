# `kernel` 库与二进制入口（`lib.rs`、`main.rs`）

## `kernel/src/lib.rs`

```rust
#![no_std]
extern crate alloc;

pub mod driver;
pub mod fs;
pub mod hal;
pub mod logging;
pub mod mm;
pub mod net;
mod panic;
mod sync;
mod syscall;
pub mod task;
mod trap;
```

- 库名 `sparkle_kernel`（`kernel/Cargo.toml` 的 `[lib] name`）；`#![no_std]` 并启用 `alloc`。
- 公开模块：`driver`、`fs`、`hal`、`logging`、`mm`、`net`、`task`；私有模块：`panic`、`sync`、`syscall`、`trap`。
- 依赖方向：`kernel` 依赖 `ostd`、`virtio`、`sparkle-console`、`sparkle-syscall-macros`、`log`、`bitflags`、`ext4-view`、`spin`（见 `kernel/Cargo.toml`）；不依赖 `tests` crate，不包含任何 `unsafe` 块或 `unsafe fn`，仅使用 `#[unsafe(no_mangle)]` 属性导出 C 符号。

## `kernel/src/main.rs`

```rust
#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> !
```

入口行为：

1. `sparkle_kernel::logging::init()`：安装 `log` 全局日志器并设置最大级别 `Info`。
2. `sparkle_kernel::mm::init()`：初始化堆与物理页分配器。
3. 若 `sparkle_kernel::hal::USER_MODE_SUPPORTED` 为 `true`（riscv64 与 loongarch64 均为 `true`，host 回退为 `false`）：
   - `sparkle_kernel::fs::init()`：探测块设备、挂载 EXT4、安装根文件系统并确保 `/tmp` 与 `/init`。
   - `sparkle_kernel::task::run_init()`：加载 `/init` 并进入用户态 PID 1；正常情况下不返回（内部最终调用 `enter_user_root_phys` 或 `hal::exit`）。
4. `sparkle_kernel::hal::exit(0)`：以状态 0 主动关机，返回类型 `!`。

不变量：`kernel_main` 不返回；`USER_MODE_SUPPORTED == false` 时不初始化文件系统与任务，直接关机退出。二进制名 `sparkle-kernel`，由 `ostd` 的架构 `_start` 在完成栈设置与 `.bss` 清零后调用。
