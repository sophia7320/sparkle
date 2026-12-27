# `kernel::mm`

源文件：`mm/mod.rs`、`mm/api.rs`。

## 全局分配器与初始化

```rust
#[global_allocator]
static ALLOCATOR: ostd::alloc::KernelAllocator = ostd::alloc::KernelAllocator; // 私有

pub fn init();
pub fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno>;
pub fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno>;
pub mod api;
```

- `ALLOCATOR` 为内核唯一 `#[global_allocator]`，直接使用 `ostd::alloc::KernelAllocator`；`alloc` 失败遵循 `alloc` crate 的 `handle_alloc_error`。
- `pub fn init()`：调用 `ostd::alloc::init()` 初始化静态堆；读取 `let (start, end) = crate::hal::ram_range();` 并调用 `ostd::mm::init(start, end)` 初始化物理页分配器与内容页帧锁表。
- 依赖：`ostd::alloc::{init, KernelAllocator}`、`ostd::mm::{init, UserAddr}`、`crate::hal::ram_range`。

## 用户内存拷贝

```rust
pub fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno>;
pub fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno>;
```

实现均通过 `crate::task::process::with_current_process` 获取当前进程 `SharedSpace`：

- `copy_from_user`：`space.with_user_read(addr, data.len(), |buffers: &[&[u8]]| ...)`，把逐页只读切片按字节 `zip` 复制到 `data`；闭包检查全部目标字节已填充；无当前进程/无地址空间、跨页范围越界或权限不足、`with_user_read` 返回 `None` 或未消费完字节时返回 `Err(Errno::EFAULT)`。
- `copy_to_user`：`space.with_user_write(addr, data.len(), |buffers: &mut [&mut [u8]]| ...)`，把 `data` 按字节写入逐页可变切片；闭包检查全部源字节已消费；失败返回 `Err(Errno::EFAULT)`。
- 语义：`with_user_read`/`with_user_write` 在进入页切片闭包前完成 `MmState::map_lazy_range`（需求分页）与 `AddressSpace` 页映射锁/内容页帧锁获取；闭包在当前进程 `Slot` 与页帧锁持有期间仅做逐字节复制，不阻塞。`data.len()==0` 时 `AddressSpace::with_user_*` 直接以空切片调用闭包，但仍要求存在当前进程与地址空间，否则返回 `EFAULT`。单页范围（`pages == 1`）使用栈上单元素切片数组与单页帧锁直接调用闭包，不分配 `Vec`。
- 零成本说明：按页切片通过迭代器 `for`/`zip` 展开，不分配中间缓冲区；错误统一映射为 `EFAULT`。

## `mm::api`

`#[syscall_api] mod handlers` 生成 `Syscall` 枚举与 `dispatch`，并 `pub use handlers::*;` 导出下列处理函数（签名均为 `pub fn sys_*(args: &SyscallArgs) -> SyscallResult`）：

```rust
pub fn sys_brk(args: &SyscallArgs) -> SyscallResult;       // Brk = 214
pub fn sys_munmap(args: &SyscallArgs) -> SyscallResult;    // Munmap = 215
pub fn sys_mmap(args: &SyscallArgs) -> SyscallResult;      // Mmap = 222
pub fn sys_mprotect(args: &SyscallArgs) -> SyscallResult;  // Mprotect = 226
pub fn sys_mlock(args: &SyscallArgs) -> SyscallResult;     // Mlock = 228
pub fn sys_munlock(args: &SyscallArgs) -> SyscallResult;   // Munlock = 229
pub fn sys_mlockall(args: &SyscallArgs) -> SyscallResult;  // Mlockall = 230
pub fn sys_munlockall(args: &SyscallArgs) -> SyscallResult; // Munlockall = 231
pub fn sys_mlock2(args: &SyscallArgs) -> SyscallResult;    // Mlock2 = 284
pub fn sys_shmget(args: &SyscallArgs) -> SyscallResult;    // Shmget = 194
pub fn sys_shmctl(args: &SyscallArgs) -> SyscallResult;    // Shmctl = 195
pub fn sys_shmat(args: &SyscallArgs) -> SyscallResult;     // Shmat = 196
pub fn sys_shmdt(args: &SyscallArgs) -> SyscallResult;     // Shmdt = 197
pub fn dispatch(num: u16, args: &crate::syscall::SyscallArgs) -> Option<crate::syscall::SyscallResult>;
```

- `sys_brk`：调用 `task::process::brk_current(UserAddr::from_usize(args.args[0]))`。
- `sys_munmap`：调用 `munmap_current(UserAddr(args[0]), args[1])`。
- `sys_mmap`：调用 `mmap_current(UserAddr(args[0]), args[1], args[2], args[3], args[4] as isize, args[5])`。
- `sys_mprotect`：调用 `mprotect_current(UserAddr(args[0]), args[1], args[2])`。
- `sys_mlock` / `sys_munlock` / `sys_munlockall`：忽略参数返回 `Ok(0)`（无页锁定实现）。
- `sys_mlockall`：`args[0] & !3 != 0` 返回 `EINVAL`，否则 `Ok(0)`（接受 `MCL_CURRENT=1`/`MCL_FUTURE=2` 位，不锁定页面）。
- `sys_mlock2`：`args[2] & !1 != 0` 返回 `EINVAL`（仅接受 `MLOCK_ONFAULT=1`），否则 `Ok(0)`。
- `sys_shmget`：调用 `task::process::shmget(args[0] as i32, args[1], args[2])`（SysV 共享内存段创建/查找）。
- `sys_shmctl`：调用 `task::process::shmctl(args[0] as i32, args[1])`（仅实现 `IPC_RMID`）。
- `sys_shmat`：调用 `task::process::shmat(args[0] as i32, UserAddr::from_usize(args[1]), args[2])`（挂接共享内存段）。
- `sys_shmdt`：调用 `task::process::shmdt(UserAddr::from_usize(args[0]))`（解除本进程共享内存挂接）。
- SysV 共享内存的段表、错误码、权限与 fork 语义见 `task/process.md`；具体地址空间/映射语义见 `task/process.md`（`SharedSpace`/`MmState`）。
