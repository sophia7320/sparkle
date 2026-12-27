# 系统调用基础设施与覆盖

[架构总览](README.md) / 系统调用

## 注解式声明与分派

- `syscall-macros/` 提供过程宏：
  - `#[syscall_api]` 标注子系统 API 模块。
  - `#[syscall(Name, Num)]` 标注模块内处理函数。
- 宏为模块生成模块内 `enum Syscall { Name = Num, ... }` 与 `pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>`；分派通过编译期生成的 `match` 完成，不依赖链接段或运行时表。
- 宏校验同一模块内 syscall 名与编号唯一；无处理函数的模块生成空 `enum Syscall {}` 与始终返回 `None` 的 `dispatch`。
- `net/api.rs` 为手工分派，其余子系统使用宏生成；`hal/api.rs` 不注册编号。

## 中央分派

`kernel/src/syscall/mod.rs` 定义：

- `SyscallArgs { args: [usize; 6] }`。
- Linux 负数风格 `Errno`（`as_isize()` 转换）；`SyscallResult = Result<isize, Errno>`。
- 用户字符串/argv 读取辅助函数。
- C-ABI 入口 `sparkle_syscall_dispatch(num, a0..a5)`。
- 按固定顺序链式调用各子系统 `dispatch`：

```text
fs::api::dispatch
  -> net::api::dispatch
  -> mm::api::dispatch
  -> task::api::dispatch
  -> hal::api::dispatch
  -> sync::api::dispatch
  -> syscall::api::dispatch
  -> Err(Errno::ENOSYS)
```

- 未知编号、超出 `u16` 的编号与各模块未处理的编号统一映射为 `ENOSYS`。
- `trap.rs` 的用户态系统调用路径：`advance_sepc(4)` → `prepare_syscall` → `sparkle_syscall_dispatch` → `finish_syscall`；timer 中断优先于系统调用处理。
- 用户态系统调用入口经各架构 trap handler 进入 `ostd`，保存 `TrapFrame` 后调用 `__sparkle_trap_rust`；`TrapFrame` 布局与字段偏移由 `ostd::hal` 定义。

接口见 [kernel/syscall.md](../interface/kernel/syscall.md) 与 [syscall-macros/lib.md](../interface/syscall-macros/lib.md)。

## 子系统覆盖

当前共 **122 个独立编号**、**122 个处理函数**；按子系统分派注册项为 **123 项**（`198` 由 `fs::api` 的 `sys_socket` 包装与 `net::api` 分派共享，`net` 的 `202`/`242` 共用 `accept_impl`）：

| 子系统 | 分派注册编号数 | 说明 |
| --- | --- | --- |
| `fs` | 41 | 路径、fd、`readv`/`writev`、fcntl、时间戳、`ppoll`/`pselect6`、`socket` 包装、`socketpair`、`statx` |
| `net` | 15（手工分派） | socket 编号 `198`、`200..212`、`242`；`198` 与 `fs` 共享、在中央分派中由 `fs::api` 先命中，`202`/`242` 复用 `accept_impl`（15 个编号由 14 个实现函数处理） |
| `mm` | 13 | `brk`/`munmap`/`mmap`/`mprotect`、mlock 占位与 SysV 共享内存 `shmget/shmctl/shmat/shmdt` |
| `task` | 52 | 进程/线程、执行、等待、信号、定时器、调度占位、rlimit、时间与系统信息 |
| `sync` | 1 | `Futex 98` |
| `syscall` | 1 | `Syslog 116` |
| `hal` | 0 | 空模块 |

合计 123 个分派注册项覆盖 122 个独立编号；`fs`/`mm`/`task`/`sync`/`syscall` 的 108 个 `#[syscall]` 标注函数与 `net` 的 14 个实现函数构成 122 个不同处理函数。完整编号到处理函数的映射表见 [内核接口索引（系统调用映射表）](../interface/kernel/README.md#系统调用映射表)。

fd 相关的 `Read`/`Write`/`Fcntl`/`Close` 对 socket、管道、socketpair 与普通文件的归属统一由 `fs/fd.rs` 的 `FileObject` 分派；`net::api` 不再前置拦截 `fs` 编号，而是向 `fs/fd` 暴露 `socket_read`/`socket_write`/`socket_fcntl_flags`/`socket_set_flags` 及就绪辅助函数。

## 兼容性最小实现

以下语义为兼容性占位或有限实现，具体行为以对应 `api.rs` 与接口文档为准：

| 领域 | 行为 |
| --- | --- |
| 凭证 | uid/gid 相关调用返回 0，无权限检查 |
| 调度参数 | `SchedGetAffinity` 返回 CPU0 掩码；`SchedGetPriorityMax/Min` 返回 99/1；设置类调用不改变运行队列行为 |
| 持久化 | `Fsync`/`Fdatasync`/`Msync` 不写回，直接成功 |
| 挂载/统计 | `Mount`/`Umount2` 仅验证目标目录存在；`Statfs`/`Fstatfs` 返回固定参数 |
| 链接/IO | `Readlinkat` 对缺失路径返回 `ENOENT`、对现有路径返回 `EINVAL`；`Ioctl` 除 RTC 读取外返回 `ENOTTY` |
| 进程信息 | `Setsid` 返回当前 pid；`Getrusage` 清零 `rusage`；`ExitGroup` 复用单任务 `Exit` |
| 内存锁定 | `Mlock`/`Munlock`/`Munlockall` 恒成功；`Mlockall`/`Mlock2` 仅校验 flags |
| rlimit | `Prlimit64` 维护 16 项表，仅 `RLIMIT_NOFILE` 约束 fd 分配 |
| 信号 | 单 pending 位、无排队；无 `SA_RESTART`/`sigwaitinfo`/作业控制；`RtSigtimedwait` 与 `RtSigsuspend` 已注册 |
| poll/select | `Pselect6`/`Ppoll` 忽略 sigmask 与 except 集合；普通文件及标准流按请求事件视为就绪；管道/socketpair/socket 按真实队列就绪；超时可被信号打断返回 `EINTR` |
| 网络 | socket 选项仅常见子集；loopback 网络栈，无真实网卡收发 |
| 共享内存 | SysV 子集：`shmget` 194、`shmctl` 195（仅 `IPC_RMID`）、`shmat` 196、`shmdt` 197 |

## 相关接口

- [kernel/syscall.md](../interface/kernel/syscall.md)
- [kernel/README.md](../interface/kernel/README.md)：系统调用映射表、分派顺序与锁顺序。
- [fs/api.md](../interface/kernel/fs/api.md)
- [net/api.md](../interface/kernel/net/api.md)
- [mm.md](../interface/kernel/mm.md)
- [task/api.md](../interface/kernel/task/api.md)
- [sync.md](../interface/kernel/sync.md)
