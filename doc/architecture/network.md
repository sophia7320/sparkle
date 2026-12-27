# 网络子系统（loopback）

[架构总览](README.md) / 网络

## 模型

`kernel/src/net` 实现 AF_INET/AF_INET6 的进程内环回 socket 栈：

- 使用按 socket token 索引的 `Socket` 状态与队列，不经过真实网卡或 virtio-net。
- TCP：面向连接的字节队列；每个对端接收队列上限 256 KiB。
- UDP：报文队列；每 socket 最多 16 个报文，单报文最大 65536 字节。
- 地址：IPv4 `127.0.0.1`、IPv6 `::1` 与 IPv4-mapped IPv6 地址转换；未绑定端口从 40000 起分配。
- socket 作为 `FileObject::Socket(token)` 保存在统一 fd 表中。`read`/`write`/`fcntl`/`close` 经 `fs/fd.rs` 调用 `net::api` 的辅助函数；`fd::poll_revents`/`select_ready` 调用 `socket_select_ready`。

```mermaid
flowchart LR
    app["用户态 socket 调用"] --> sys["net::api 手工 dispatch"]
    sys --> state["Socket 状态与队列（按 token）"]
    app --> fd["fs/fd FileObject::Socket(token)"]
    fd --> helpers["net::api socket_read / socket_write / fcntl / select"]
    helpers --> state
    fd --> poll["ppoll / pselect6 就绪计算"]
    poll --> state
    task["等待任务"] --> wait["WaitingFutex + net::WAKE_ID"]
    state --> wait
```

## 支持的 socket 操作

| 类别 | 操作 |
| --- | --- |
| 创建与连接 | `socket`（`AF_INET`/`AF_INET6`，`SOCK_STREAM`/`SOCK_DGRAM`）、`bind`、`listen`、`accept`/`accept4`、`connect`、`shutdown` |
| 地址 | `getsockname`、`getpeername` |
| 传输 | `sendto`/`recvfrom`、`sendmsg`/`recvmsg`、`read`/`write` |
| 选项 | `setsockopt`/`getsockopt`：`SO_REUSEADDR`、`SO_SNDBUF`、`SO_RCVBUF`、`TCP_NODELAY`、`IPV6_V6ONLY` 等常见子集 |
| 状态与等待 | `fcntl` 的 `O_NONBLOCK`/`F_GETFL`/`F_SETFL`、`close`、`ppoll`/`pselect6` 的 socket 就绪等待 |

## 阻塞与唤醒

- `accept`/`connect`/`read`/`write`/`sendto`/`recvfrom`/`sendmsg`/`recvmsg` 在无数据、队列满或未就绪时，通过任务 `WaitingFutex`（`futex_addr = net::WAKE_ID`）阻塞。
- 正常网络唤醒由 `net::wake_net` 返回后回退 `sepc` 重试系统调用；信号打断返回 `EINTR`。`net::wake_net` 通过 `wake_net_waiters` 在单次 `TASK_MANAGER` 锁内唤醒 `WaitingFutex + WAKE_ID` 与全部 `WaitingPoll` 任务，不分配全量 pid 列表。
- `CloseEvents::wake` 在释放 `TASK_MANAGER` 后调用 `net::with_net` 清理 socket token 并调用 `wake_net`；`net` 闭包不调用 VFS。
- 锁顺序：`NET -> TASK_MANAGER -> FdTable.slots`；`FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER` 不涉及网络路径。

## `virtio-net` 状态

- `kernel::driver::probe_net()` 使用与块设备相同的 `Transport`/`DmaBuffer` 适配，探测 virtio-net（MMIO device id 1 或 PCI 设备 ID `0x1000`/`0x1041`），构造 `VirtioNet`。
- 已完成设备复位、`NetFeatures`（`MAC`、`STATUS`、modern `VERSION_1`）协商、接收/发送队列（索引 0/1）配置与 MAC 地址读取。
- 当前不执行包收发，也未接入 `kernel/src/net` 的 loopback 网络栈。

## 验证与限制

- 官方测试中 loopback TCP/UDP 栈覆盖 `iperf` 测例 6/6。
- 不支持 ICMP、raw socket、真实路由或网卡收发；socket 选项为常见子集；无 `epoll`。
- `pselect6`/`ppoll` 忽略 sigmask 与 except 集合；普通文件与标准流按请求事件视为就绪。
- 完整限制见 [limits.md](limits.md)。

## 相关接口

- [kernel/net/mod.md](../interface/kernel/net/mod.md)
- [kernel/net/api.md](../interface/kernel/net/api.md)
- [virtio/net.md](../interface/virtio/net.md)
- [driver/virtio.md](../interface/kernel/driver/virtio.md)
- [fs/fd.md](../interface/kernel/fs/fd.md)
- [任务 IO 等待](task/io.md)
