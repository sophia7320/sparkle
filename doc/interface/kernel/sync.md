# `kernel::sync`

源文件：`sync/mod.rs`、`sync/api.rs`。

## 模块导出

```rust
// sync/mod.rs
pub mod api;
```

`sync` 为私有模块，不重导出锁实现；内核直接使用 `ostd::sync::{Mutex, RwLock, SingleHart}`（见各子系统文档）。`sync::api` 通过 `#[syscall_api]` 生成 `enum Syscall { Futex = 98 }`、`pub fn dispatch(num: u16, args: &crate::syscall::SyscallArgs) -> Option<crate::syscall::SyscallResult>`，并导出：

```rust
pub fn sys_futex(args: &SyscallArgs) -> SyscallResult; // Futex = 98
```

## `sys_futex` 契约

处理函数：

```rust
#[syscall(Futex, 98)]
pub fn sys_futex(args: &SyscallArgs) -> SyscallResult;
```

- 参数：`addr = UserAddr::from_usize(args.args[0])`；`op = args.args[1]`；`cmd = op & 0x7f`（掩去 `FUTEX_PRIVATE_FLAG` 等高位）。
- 私有辅助 `read_timeout_ms(addr: usize) -> Result<Option<u64>, Errno>`：
  - `addr == 0` 返回 `Ok(None)`；
  - 从用户地址读取 16 字节 `timespec`（小端）：`sec: u64 = buf[..8]`、`nsec: u64 = buf[8..]`；
  - `nsec >= 1_000_000_000` 返回 `Err(Errno::EINVAL)`；
  - 返回 `Ok(Some(sec.saturating_mul(1000).saturating_add(nsec.div_ceil(1_000_000))))`（毫秒，向上取整）。
- 分派：
  - `FUTEX_WAIT = 0`：`expected = args.args[2] as u32`；`timeout = read_timeout_ms(args.args[3])?`；调用 `process::futex_wait(addr, expected, timeout)`。
  - `FUTEX_WAKE = 1`：调用 `process::futex_wake(addr, args.args[2])`。
  - `FUTEX_WAIT_BITSET = 9`：`expected = args.args[2] as u32`；读取 `timeout` 后将其作为绝对时间换算为剩余毫秒：`timeout.map(|ms| ms.saturating_sub(crate::hal::current_time_ms()))`；调用 `process::futex_wait(addr, expected, timeout)`。
  - `FUTEX_WAKE_BITSET = 10`：调用 `process::futex_wake(addr, args.args[2])`（忽略 bitset 参数）。
  - `FUTEX_REQUEUE = 3 | FUTEX_CMP_REQUEUE = 4`：`wake = args.args[2]`、`requeue = args.args[3]`、`new_addr = UserAddr::from_usize(args.args[4])`；调用 `process::futex_requeue(addr, new_addr, wake, requeue)`。
  - 其他命令：`Err(Errno::ENOSYS)`。

底层进程等待/唤醒语义与队列行为见 `task/process.md`（`futex_wait`/`futex_wake`/`futex_requeue`）。
