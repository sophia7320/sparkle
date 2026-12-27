# `kernel::task::init`

源文件：`task/init.rs`，通过 `task/mod.rs` 重导出为 `kernel::task::run_init`。

```rust
pub fn run_init()
```

行为：

1. 通过 `crate::fs::vfs::with_vfs` 确保 `/tmp` 存在：闭包 `if vfs.is_dir("/tmp") { true } else { vfs.mkdir("/tmp") }`；结果整体被忽略（失败不中止启动）。
2. 调用 `crate::task::process::start_init()`；该函数加载 `/init`、建立 PID 1、调用 `ostd::hal::enable_timer_interrupt()` 启用 supervisor timer，然后在成功路径经 `ostd::task::enter_user_root_phys` 进入用户态且不返回（`-> !`），失败路径调用 `crate::hal::exit(1)`；因此 `run_init` 在实践中不返回。

依赖：`crate::fs::vfs::with_vfs`、`crate::task::process::start_init`。
