# `kernel::syscall` 与系统调用宏

源文件：`syscall/mod.rs`、`syscall/api.rs`、`syscall-macros/src/lib.rs`。

## 重导出与接口类型

```rust
pub mod api;

#[allow(unused_imports)]
pub use sparkle_syscall_macros::syscall;
pub use sparkle_syscall_macros::syscall_api;

#[derive(Clone, Copy, Debug)]
pub struct SyscallArgs {
    pub args: [usize; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(isize)]
pub enum Errno {
    EPERM = 1,
    ENOENT = 2,
    ESRCH = 3,
    EINTR = 4,
    ENOEXEC = 8,
    EBADF = 9,
    ECHILD = 10,
    EAGAIN = 11,
    ENOMEM = 12,
    EFAULT = 14,
    EEXIST = 17,
    ENOTDIR = 20,
    EINVAL = 22,
    EMFILE = 24,
    ENOTTY = 25,
    EPIPE = 32,
    ERANGE = 34,
    ENOSYS = 38,
    ETIMEDOUT = 110,
    EPROTONOSUPPORT = 93,
    EOPNOTSUPP = 95,
    EAFNOSUPPORT = 97,
    EADDRINUSE = 98,
    EADDRNOTAVAIL = 99,
    ECONNRESET = 104,
    EISCONN = 106,
    ENOTCONN = 107,
    ECONNREFUSED = 111,
    EINPROGRESS = 115,
    ENOTSOCK = 88,
    EDESTADDRREQ = 89,
    EMSGSIZE = 90,
}

impl Errno {
    pub const fn as_isize(self) -> isize; // -(self as isize)
}

pub type SyscallResult = Result<isize, Errno>;
```

说明：`Errno` 的判别值与 Linux asm-generic 一致（当前包含 `EINTR = 4`），`as_isize()` 返回负值供 ABI 使用；当前枚举只包含内核实际使用的错误号，未列出的错误号不可表达。

## 系统调用处理函数契约

全部处理函数签名为：

```rust
pub fn <handler>(args: &SyscallArgs) -> SyscallResult
```

`args.args` 对应寄存器 `a0..a5`，按小端/架构 ABI 解释。处理函数在当前进程 trap 现场已保存（`prepare_syscall` 完成）后调用；返回 `Ok(value)` 为成功返回值，`Err(err)` 由分派入口转换为 `err.as_isize()`。需要阻塞的处理函数通过进程状态（`WaitingPipe`/`WaitingChild`/`Sleeping`/`WaitingFutex`/`WaitingPoll`/`WaitingSignal`）与保存的 `TrapFrame` 协作等待，不返回内核阻塞循环；信号可打断阻塞路径使保存的 `ctx` 返回 `EINTR`（`Errno::EINTR=4`）；具体见各子系统与 `task/process.md`。

## 字符串与参数读取辅助函数

```rust
pub fn read_user_cstring(addr: ostd::mm::UserAddr) -> Option<alloc::string::String>;
pub fn read_user_string_array(addr: ostd::mm::UserAddr) -> Option<alloc::vec::Vec<alloc::string::String>>;
```

- `read_user_cstring`：从 `addr` 起最多读取 256 字节，按当前页剩余长度分块调用 `crate::mm::copy_from_user`（跨页时在页边界拆分）；每块扫描首个 `0` 字节，截断后返回 `String::from_utf8(bytes).ok()`；达到 256 字节仍无 NUL 或任何拷贝失败返回 `None`。因此路径/字符串最长 255 字节，必须含 NUL，UTF-8 校验失败返回 `None`。
- `read_user_string_array`：供 `argv` 与 `envp` 使用；`addr.as_usize() == 0` 返回 `Some(Vec::new())`；否则 `index in 0..256usize`，读取每个 8 字节用户指针（小端 `u64 as usize`）；`checked_add(index * 8)?`、`copy_from_user` 失败返回 `None`；指针为 0 返回已收集的 `Vec<String>`；每个非空指针经 `read_user_cstring` 读取，失败返回 `None`；256 个指针槽均非空（未遇 NULL）返回 `None`。最多读取 256 个指针槽，因此返回的字符串项最多 255 个。

## 中央分派

```rust
pub fn dispatch(num: u16, args: &SyscallArgs) -> SyscallResult;
pub extern "C" fn sparkle_syscall_dispatch(
    num: usize,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
    a5: usize,
) -> isize;
```

- `dispatch` 顺序链式查询：`fs::api::dispatch` → `net::api::dispatch` → `mm::api::dispatch` → `task::api::dispatch` → `hal::api::dispatch` → `sync::api::dispatch` → `syscall::api::dispatch`；全部返回 `None` 时为 `Err(Errno::ENOSYS)`。`fs::api` 处理 41 个编号（含 `Readv` 65、fd 操作、`Socket` 198 包装与 `SocketPair` 199、`pselect6`/`ppoll`、`msync`），`net::api` 手工处理 15 个 socket 编号 `{198,200..212,242}`（`198` 由 `fs::api::sys_socket` 调用），`mm::api` 处理 13 个（含 `Brk 214`/`Munmap 215`/`Mmap 222`/`Mprotect 226`、`Mlock` 228/`Munlock` 229/`Mlockall` 230/`Munlockall` 231/`Mlock2` 284 与 SysV `Shmget 194`/`Shmctl 195`/`Shmat 196`/`Shmdt 197`），`task::api` 处理 52 个（含 `RtSigsuspend` 133、`RtSigtimedwait` 137、`Prlimit64` 261、`GetRandom` 278、`setsid`/`getrusage`）；`sync::api` 处理 1 个（`Futex 98`），`syscall::api` 处理 1 个（`Syslog 116`），`hal::api` 为空模块（0 个）。各子系统分派注册项共 123 项（`fs` 41 + `net` 15 + `mm` 13 + `task` 52 + `sync` 1 + `syscall` 1），覆盖 122 个独立编号；唯一跨模块共享编号 198 由 `fs` 优先命中包装后转发 `net::api::dispatch(198)`，`net` 的 `202`/`242` 共用 `accept_impl`，因此不同处理函数为 122 个。
- `sparkle_syscall_dispatch`：`#[unsafe(no_mangle)]`、`extern "C"`；把 `a0..a5` 放入 `SyscallArgs`；`u16::try_from(num)` 失败直接返回 `Errno::ENOSYS.as_isize()`；成功则 `Ok(v) => v`、`Err(e) => e.as_isize()`。trap 入口通过该 C-ABI 符号调用。`fs::api` 先于其余子系统查询，`net::api` 分派 socket 编号（`Socket` 198 经 `fs::api` 包装）；`fd` 槽表与打开文件描述操作由 `fs::fd` 提供服务（见 `fs/fd.md`）。

## 宏契约（`sparkle-syscall-macros`）

### `#[syscall_api]`

```rust
#[syscall_api]
mod handlers { ... }
```

当前宏的实际解析规则（`syscall-macros/src/lib.rs`）：

- 属性参数 `_attr` 被忽略；本仓库中所有调用均为无参数 `#[syscall_api]`，`kernel` 未使用 `ctx = ...` 等参数形式。
- 被标注项必须是内联模块（`mod handlers { ... }` 或 `mod handlers {}`）；外部模块路径 `mod handlers;` 报错 `#[syscall_api] requires an inline module`。
- 扫描模块内函数项，剥离函数上的 `#[syscall(...)]` 属性：解析 `#[syscall(Name, Num)]`，`Name` 为路径取最后一段标识符（syscall 变体名），`Num` 为 `u16` 字面量；一个函数上重复 `#[syscall]` 报错；同一模块内重复变体名报 `duplicate syscall name`，重复编号报 `duplicate syscall number`；其他函数属性原样保留。
- 生成：
  - 有处理函数时：`#[repr(u16)] #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Syscall { Name = Num, ... }`；
  - 无处理函数时：`#[allow(dead_code)] #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Syscall {}`；
  - 始终生成：
    ```rust
    #[allow(dead_code)]
    pub fn dispatch(
        num: u16,
        args: &crate::syscall::SyscallArgs,
    ) -> Option<crate::syscall::SyscallResult> {
        let _ = args;
        match num {
            #num => Some(#handler(args)),
            _ => None,
        }
    }
    ```
- 宏不检查处理函数签名/返回类型，也不生成 `ctx` 参数；处理函数必须可按 `#handler(args)` 调用并返回可包装为 `Option<Result<isize, Errno>>` 的类型。
- 使用模式：子系统定义私有 `mod handlers { ... }` 后 `pub use handlers::*;`，将 `Syscall`、`dispatch` 及所有 `pub` 处理函数导出到 `api` 模块。`#[syscall]` 本身在宏展开外层被剥离；若单独出现在 `#[syscall_api]` 之外，`#[proc_macro_attribute] fn syscall` 返回编译错误 `#[syscall] must be used inside a #[syscall_api] module`。
- 零成本：`dispatch` 展开为编译期 `match`，无静态表、无链接段、无运行时注册或查询。

## `syscall::api`

`syscall/api.rs` 通过 `#[syscall_api]` 注册 1 个处理函数：

```rust
#[syscall(Syslog, 116)]
pub fn sys_syslog(args: &SyscallArgs) -> SyscallResult;
```

- 读取 `action = args.args[0]`：`3 | 4 => Ok(0)`；`10 => Ok(4096)`；`8 | 5 | 6 | 7 | 9 => Ok(0)`；其他返回 `Err(Errno::EINVAL)`。不执行实际 syslog 读写。
