# `sparkle-tests`

源码：`tests/src/lib.rs`、`tests/src/main.rs`、`tests/src/page.rs`、`tests/src/block.rs`、`tests/src/ext4.rs`、`tests/src/frame_lock.rs`、`tests/build.rs`、`tests/Cargo.toml`。

独立测试 crate（`no_std` 库 + `sparkle-test-kernel` 二进制）：链接进测试内核，提供页分配器自测、帧锁/COW 回归、块设备正确性与 EXT4 smoke 测试。

## 依赖与构建

- 依赖：`ext4-view = 1.0.0`（`default-features = false`）、`ostd`、`sparkle-kernel`、`sparkle-console`。
- `tests/build.rs`：按 `CARGO_CFG_TARGET_ARCH` 选择 `ostd/src/hal/linker/<arch>.ld`，向 rustc 传 `-T<script>` 与 `--gc-sections`；脚本变化触发重构建。

## 库导出（`tests/src/lib.rs`）

```rust
pub use block::run_block_correctness;
pub use ext4::run_ext4_smoke;
pub use frame_lock::run_frame_lock_tests;
pub use page::run_page_allocator;

/// 按磁盘镜像内容选择 EXT4 smoke 或块设备正确性测试。
pub fn run_disk_tests(mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>);
```

- `run_disk_tests(mount)`：
  - `sparkle_kernel::driver::probe_block()` 返回 `None` 时输出 `virtio-blk: not found` 并返回。
  - 读取扇区 0 到 4096 字节缓冲；若读取成功且偏移 `0x438` 的 u16 小端值等于 `0xEF53`（`EXT4_SUPERBLOCK_MAGIC`），调用 `ext4::run_ext4_smoke_with(blk, mount)`，否则调用 `block::run_block_correctness_with(blk)`。
- 依赖：`sparkle_kernel::driver::{VirtioBlk, probe_block}`、`ext4_view::{Ext4, Ext4Error}`、`sparkle_console::println`。

## 测试入口

### `page::run_page_allocator()`（`page.rs`）

```rust
pub fn run_page_allocator();
```

- 经 `ostd::mm::{PAGE_SIZE, alloc_pages, free_pages}` 分配 1 页与 4 页，校验 1 页按 `PAGE_SIZE` 对齐、4 页按 `4 * PAGE_SIZE` 对齐且地址不同；释放后输出 `page allocator: OK`；失败分支输出 `page allocator: FAILED (...)` 并释放已分配页。

### `block::run_block_correctness()`（`block.rs`）

```rust
pub fn run_block_correctness();
pub(crate) fn run_block_correctness_with(mut blk: VirtioBlk);
```

- `run_block_correctness`：探测块设备；无设备输出 `block correctness: no virtio-blk device` 并返回。
- `run_block_correctness_with`：检查并输出 `block correctness: OK` 或 `block correctness: FAILED`。
- 检查项（`check_block_correctness`）：
  - 容量非 0；
  - 4096 字节模式写扇区 0、读回一致；
  - 512 字节模式写扇区 8、读回一致；
  - 再次读扇区 0 未被扇区 8 写入破坏；
  - `read_sectors(capacity, ..)` 与 `write_sectors(capacity, ..)` 返回 `BlockError::OutOfRange`；
  - 长度 100（非 512 倍数）与 16896（超过 16384）返回 `BlockError::InvalidArgument`；
  - `sector = u64::MAX` 返回 `BlockError::OutOfRange`；
  - 空缓冲读返回 `Ok(())`。

### `ext4::run_ext4_smoke(mount)`（`ext4.rs`）

```rust
pub fn run_ext4_smoke(mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>);
pub(crate) fn run_ext4_smoke_with(mut blk: VirtioBlk, mount: fn(VirtioBlk) -> Result<Ext4, Ext4Error>);
```

- 探测块设备并输出容量（`virtio-blk: capacity <n> sectors`）。
- 读扇区 0 校验超级块魔数 `0xEF53`（偏移 `0x438`），输出 `ext4 superblock: OK` 或错误信息。
- 调用 `mount(blk)` 挂载；输出 `ext4 mount: OK` 或失败信息。
- 遍历根目录 `read_dir("/")`（最多打印前 16 项，输出总项数）；检查 `/basic/hello.txt` 存在且内容等于 `b"sparkle-ext4-ok\n"`，输出 `ext4 read: OK` 或错误信息。

### `frame_lock::run_frame_lock_tests()`（`frame_lock.rs`）

```rust
pub fn run_frame_lock_tests() -> bool;
```

- 依次执行并短路检查：
  1. `ostd::mm::frame_lock_self_check()`：帧锁表范围、索引与读写互斥自检；
  2. `user_access_locking_check`：`AddressSpace` 多页映射、`with_user_write`/`with_user_read` 分页切片（跨页起始偏移 123、整页、尾段）与模式读写、标量 `read_user`、只读页拒绝写入；
  3. `cow_resolution_check`：COW 写解析与父子隔离；
  4. `cow_permission_extension_check`：COW 权限扩展；
  5. `cow_permission_matrix_check`：读/写/执行权限组合下的 COW 行为；
  6. `cow_readonly_after_fork_check`：fork 后只读共享页与写拒绝；
  7. `multi_page_cow_range_check`：跨多页 COW 范围访问与校验。
- 全部成功输出 `frame lock: OK` 返回 `true`；失败输出 `frame lock: FAILED (<reason>)` 返回 `false`。
- 测试用户虚拟地址基址 `TEST_BASE = 0x2000_0000`；辅助函数仅测试内部使用。

## 测试内核入口（`tests/src/main.rs`）

```rust
#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> !;
```

- 执行顺序：`sparkle_kernel::logging::init()` → `sparkle_kernel::mm::init()` → `sparkle_tests::run_page_allocator()` → `sparkle_tests::run_frame_lock_tests()`（失败则 `sparkle_kernel::hal::exit(1)`）→ `sparkle_tests::run_disk_tests(sparkle_kernel::fs::mount)` → `sparkle_kernel::hal::exit(0)`。
- 测试内核与正常内核共享 `ostd` 与 `sparkle-kernel` 库，入口 `_start` 来自 `ostd` HAL 汇编（链接脚本由 `tests/build.rs` 指定）。
- 测试进程退出由 `hal::exit` 触发机器关机（失败快速结束，不等待超时）。

## 约束

- 测试库不得由内核正常构建链接（仅测试二进制 `sparkle-test-kernel` 依赖）；测试不进入内核普通初始化路径。
- 块设备测试不依赖内核初始化阶段调用；由测试内核显式调用 `run_disk_tests`。
- 信任边界：磁盘镜像内容、virtio-blk 设备行为、`sparkle_kernel::fs::mount` 对 `VirtioBlk` 的适配。
