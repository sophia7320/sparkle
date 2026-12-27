# `kernel::fs`

源文件：`fs/mod.rs`。

## 模块与导出

```rust
#[allow(dead_code)]
mod ext4;
#[allow(unused_imports)]
pub use ext4::mount;

pub mod api;
pub mod fd;
pub mod fs_impls;
pub mod vfs;

const EMBEDDED_INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sparkle-init")); // 私有
pub fn init();
```

- `mount` 为 `ext4::mount` 的重导出（见 `fs/ext4.md`）。
- `api`：文件系统 syscall 处理函数与宏生成分派（见 `fs/api.md`）。
- `fd`：`FdTable`/`FdSlot`（每槽 `FD_CLOEXEC`）、`FileObject`、`FileDescription`、`CloseEvents` 与 fd 分发函数（见 `fs/fd.md`）。
- `vfs`：`Vfs` trait（含 `set_times`）、`TimeSpec`、`FileMeta`（含 `atime`/`mtime`/`ctime`）、`PipePoll`、全局 VFS 安装与路径规范化（见 `fs/vfs.md`）。
- `fs_impls`：`RootFs`（含独立 `/dev/shm` `MemVfs` 路由）、`Ext4Overlay`、`MemVfs`、`ProcFs`、`DevFs`（见 `fs/fs_impls.md`）。
- `EMBEDDED_INIT`：由 `kernel/build.rs` 编译 `tests/user/init.c` 与 `init_start.S` 生成的 freestanding `/init` 镜像字节，位于 `OUT_DIR/sparkle-init`；host/未支持架构可生成空字节占位。

## `pub fn init()`

启动时文件系统初始化：

1. `crate::driver::probe_block()`；无设备则 `log::warn!("fs: no block device")` 并返回。
2. `mount(blk)`；失败则 `log::error!("fs: ext4 mount failed: {err}")` 并返回。
3. `fs_impls::root::install_from_ext4(filesystem)`：以只读 EXT4 为底层、内存覆盖层/procfs/devfs 与独立 `/dev/shm` 内存文件系统构造 `RootFs` 并通过 `vfs::install` 安装为全局 VFS。
4. 若 `with_vfs(|vfs| vfs.exists("/tmp") || vfs.mkdir("/tmp"))` 不为 `Some(true)` 记录告警 `fs: failed to create /tmp`。
5. 若 `/init` 不存在，创建 `/init` 并 `write_at("/init", 0, EMBEDDED_INIT)`；整体 `with_vfs` 失败或写入失败时记录错误 `fs: failed to install /init`。
6. 无块设备或挂载失败时不安装 VFS，后续 `task::run_init()`（内部调用 `task::process::start_init`）读取 `/init` 失败并以 `crate::hal::exit(1)` 退出。

依赖：`crate::driver::probe_block`、`fs::mount`、`fs_impls::root::install_from_ext4`、`vfs::{with_vfs, install}`（间接）、`crate::task`（后续阶段）。
