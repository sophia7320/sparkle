# 管道、socketpair 与 poll/select

[架构总览](../README.md) / [任务子系统](README.md) / IO 等待

## 管道与 socketpair

- 管道与 socketpair 共享 `MemVfs` 中的有界队列；每个 pipe 容量 16 KiB。
- 读写块：写入使用 4096 字节栈块；读取先以 `pipe_poll` 判断可读，再取 `min(len, 16 KiB)` 数据，`<= 256` 字节使用栈缓冲，否则分配所需大小缓冲区；不可读时不分配缓冲区。
- 等待语义：
  - 读空管道且有写端时阻塞等待；socketpair 置 `O_NONBLOCK` 时返回 `EAGAIN`。
  - 写满且有读端时阻塞等待；同样支持 `EAGAIN`。
  - 读到无写端返回 EOF（0）；写端无读端返回 `EPIPE`。
  - 关闭或退出管道/socketpair 端时唤醒对向等待者；`wake_pipe_*` 通过 TaskManager 的 `pipe_waiters` 端点索引直接取等待者，`has_pipe_writer`/`has_pipe_reader` 查 fd 层全局端点引用计数；无网络/poll 等待者时 `wake_net_waiters()` 直接返回，避免管道事件触发全表扫描。
- `pipe2` 返回读写两端，并按 `O_CLOEXEC` 设槽标志。
- `socketpair`：
  - 支持 `AF_UNIX`（domain 1）、`SOCK_STREAM`（type 低字节 1）、protocol 0。
  - 由两条反向 pipe 组成双向队列；支持 `SOCK_CLOEXEC`/`SOCK_NONBLOCK`。
  - 保存共享原子状态标志 `flags`。
- fd 表示：
  - `FileObject::PipeRead(id)` / `PipeWrite(id)`。
  - `FileObject::SocketPair { read_id, write_id, flags }`。
- 关闭事件由 `fs/fd.rs` 的 `CloseEvents` 在任务锁外唤醒对向等待者；`CloseEvents::wake` 不得在持有 `TASK_MANAGER` 时调用。

## `ppoll` / `pselect6`

- 位于 `fs/api.rs`；`ppoll` 以 `WaitingPoll` 阻塞，`pselect6` 以 `WaitingFutex + net::WAKE_ID` 阻塞并在超时/事件唤醒后重试。
- 两者均可被信号打断返回 `EINTR`。
- 就绪计算：
  - `ppoll` 使用 `fd::poll_revents` 计算 `POLLIN`/`POLLOUT`/`POLLHUP`/`POLLERR`/`POLLNVAL`。
  - `pselect6` 使用 `fd::select_ready` 计算读写就绪。
  - 普通文件与标准输入输出按请求事件视为就绪；管道、socketpair 与 socket 按真实队列/连接状态就绪。
- 两者忽略 sigmask；`pselect6` 的 except 集合清零；`nfds > 4096` 返回 `EINVAL`。
- 无 `epoll`；`ppoll`/`pselect6` 的超时可被信号打断。

## 等待状态与唤醒

| 等待状态 | 触发来源 | 返回/行为 |
| --- | --- | --- |
| `WaitingPipe` | 管道读写阻塞、对端关闭/空间可用 | 重试读写；信号打断 `EINTR` |
| `WaitingPoll` | `ppoll` 超时或 fd 事件 | 重算 revents；信号打断 `EINTR` |
| `WaitingFutex` | futex wait、网络阻塞重试、`pselect6` 等待 | 唤醒/超时/信号；网络路径回退 `sepc` 重试 |
| `WaitingChild` | `wait4` 等待子进程 | 子进程退出唤醒；信号打断 `EINTR` |

等待截止时间会纳入 supervisor timer 的最早截止时间计算，见 [调度](scheduling.md#supervisor-timer-与用户态抢占)。

## 相关接口

- [kernel/fs/fd.md](../../interface/kernel/fs/fd.md)：`FileObject`、`CloseEvents`、`poll_revents`、`select_ready`、管道读写。
- [kernel/fs/api.md](../../interface/kernel/fs/api.md)：`pipe2`、`socketpair`、`ppoll`、`pselect6` 系统调用语义。
- [文件系统](../fs/README.md)
- [网络](../network.md)
