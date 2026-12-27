# `kernel::net::api`

源文件：`net/api.rs`。模块不使用 `#[syscall_api]` 宏，手工实现 socket 系统调用分派与 loopback TCP/UDP 处理。网络状态与同步见 [mod.md](mod.md)；文件描述符槽表与 `FileObject` 见 [../fs/fd.md](../fs/fd.md)。

## 分派入口

```rust
pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>;
```

仅匹配 15 个 socket 编号 `{198, 200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 242}`，其他编号返回 `None`。中央分派中 `Socket 198` 先由 `fs::api::sys_socket` 处理，它在调用本模块 `dispatch(198, args)` 后应用 `SOCK_CLOEXEC`/`SOCK_NONBLOCK` 并返回 fd。编号映射：

| 编号 | 处理函数 | 编号 | 处理函数 |
| --- | --- | --- | --- |
| 198 | `socket_impl` | 200 | `bind_impl` |
| 201 | `listen_impl` | 202 | `accept_impl` |
| 203 | `connect_impl` | 204 | `getsockname_impl` |
| 205 | `getpeername_impl` | 206 | `sendto_impl` |
| 207 | `recvfrom_impl` | 208 | `setsockopt_impl` |
| 209 | `getsockopt_impl` | 210 | `shutdown_impl` |
| 211 | `sendmsg_impl` | 212 | `recvmsg_impl` |
| 242 | `accept_impl` | | |

`accept4` 复用 `accept_impl`，忽略 `flags`。`close`/`read`/`write`/`fcntl`/`pselect6`/`ppoll`/`setsid`/`getrusage` 不在本模块分派：fd 与 poll 操作由 `fs::api` 经 `fs::fd` 调用本模块提供的辅助函数完成。

## 内部辅助契约

当前模块私有函数处理 socket fd 归属、用户内存与地址解析：

- `current_net_token(fd: usize) -> Result<Option<usize>, Errno>`：调用 `fd::current_object(fd)`；`FileObject::Socket(token)` 且 `net::is_token(token)` 返回 `Ok(Some(token))`；其他有效 fd 返回 `Ok(None)`；无当前进程/无效 fd 返回 `Err(EBADF)`。
- `socket_token(fd: usize) -> Result<usize, Errno>`：`current_net_token(fd)?.ok_or(Errno::ENOTSOCK)`；无效 fd 透传 `EBADF`，有效但非 net socket（管道/socketpair/文件/std/socketpair）返回 `ENOTSOCK`。
- `socket_proto(token: usize) -> Result<Proto, Errno>`：在 `net::with_net` 中取 `sockets[token].proto`，缺失返回 `ENOTSOCK`。
- `yield_now()`：置当前进程 `resched=true`。
- `block_retry_until(deadline_ms: u64) -> SyscallResult`：转发 `crate::task::process::block_retry_until(deadline_ms)`；当前 pid 不存在 `EINVAL`，置当前进程 `WaitingFutex`、`futex_addr = net::WAKE_ID`、`futex_deadline_ms = deadline_ms`，对保存的 `ctx` 回退 `sepc` 4 字节后返回 `Ok(0)`；`deadline_ms == 0` 表示无超时。`block_retry()` 等价 `block_retry_until(0)`。
- `copy_from_user`/`copy_to_user`/`read_u32_user`/`write_u32_user`：经 `crate::mm` 或 `ostd::mm::UserAddr` 访问用户缓冲，失败透传 `EFAULT`。
- `parse_sockaddr(addr: usize, len: usize) -> Result<SockAddr, Errno>`：`addr == 0 → EFAULT`；`len < 2 → EINVAL`；读 family（`u16 LE`）：`AF_INET` 要求 `len >= 16`，读 16 字节，`port = u16::from_be_bytes(raw[2..4])`，`addr[..4] = raw[4..8]`；`AF_INET6` 要求 `len >= 28`，读 28 字节，`port` 同上，`addr[..16] = raw[8..24]`；其他 `EAFNOSUPPORT`。
- `format_sockaddr(addr, domain) -> ([u8; 28], usize)`：先 `addr.converted(domain)`；IPv4 编码 `family LE`、`port BE`、地址 4 字节于偏移 4，长度 16；其他按 IPv6 编码 `family LE`、`port BE`、地址 16 字节于偏移 8，长度 28。
- `put_sockaddr(addr_ptr, len_ptr, addr, domain) -> Result<(), Errno>`：`addr_ptr == 0 → Ok(())`；`len_ptr == 0 → EFAULT`；读用户 `u32` `user_len`；写回实际长度 `actual as u32`，并按 `min(user_len, actual)` 拷贝格式化地址到 `addr_ptr`（失败 `EFAULT`）。
- `endpoint_alive(state, token) -> bool`：token 存在且（`process::has_pipe_writer(token)` 或某 listening socket 的 `pending` 含该 token）。
- `addr_matches(a, b)`：转 IPv4 后比较前 4 字节。
- `select_udp_receiver(state, from, dest, src) -> Option<usize>`：筛选 `token != from`、UDP、`bound`、`local.port == dest.port`、`has_pipe_writer(token)` 的候选；优先 connected 且 `remote.port == src.port`、`addr_matches(remote, src)` 者；其次 `!connected && dgrams.is_empty()` 者；否则第一个。
- `socket_readable(state, token) -> bool`：token 不存在返回 `true`；TCP：`read_closed` 或（`listening` 且 `pending` 非空）或（`connected` 且（`rx` 非空、`peer` 为 `None`、peer 不存在/`!endpoint_alive(peer)`/peer `write_closed`））；其他 false。UDP：`read_closed || !dgrams.is_empty()`。
- `socket_writable(state, token) -> bool`：token 不存在返回 `true`；TCP：`listening || write_closed` 或 `!connected` 返回 false（`connected` 才继续）；`peer` 存在且 `endpoint_alive(peer)` 且 `peer.rx.len() < net::TCP_RX_LIMIT` 为 true，否则 false；UDP：`!connected` 或 `remote == None` 返回 true；否则有接收者时要求 `receiver.dgrams.len() < net::UDP_RX_LIMIT`，无接收者 true。
- `udp_send(token, data: Vec<u8>, dest: Option<SockAddr>) -> Result<Option<()>, Errno>`：在 `with_net` 中 `prune_dead`；socket 不存在 `ENOTSOCK`；非 UDP `EOPNOTSUPP`；`write_closed → EPIPE`；目标取参数转换或 `remote`，均无 `EDESTADDRREQ`；本地端口为 0 时 `alloc_port`；源地址为 `loopback(domain, port)`（若原 `local` 为 any）或转换后的 `local`；写回 `socket.local`/`bound=true`；无接收者返回 `Ok(Some(()))`（静默丢弃）；接收者队列满时 `nonblock` 返回 `EAGAIN`，否则 `Ok(None)`（阻塞）；否则压入 `Datagram { data, src }` 返回 `Ok(Some(()))`。
- `udp_send_bytes(token,data,dest)`：`data.len() > UDP_MAX_PAYLOAD → EMSGSIZE`；`udp_send` 得到 `Some` 时 `wake_net(); yield_now(); Ok(len)`，`None` 时 `block_retry()`。
- `do_udp_send(token,buf,len,dest)`：`len > UDP_MAX_PAYLOAD → EMSGSIZE`；分配 `vec![0; len]`，`len > 0` 时 `copy_from_user(buf, &mut data)`；调用 `udp_send_bytes`。
- `udp_recv_state(token,len)`：`with_net` 中 `prune_dead`；不存在 `ENOTSOCK`，非 UDP `EOPNOTSUPP`；`read_closed` 返回 `Data((Vec::new(), SockAddr::any(domain), domain))`；`dgrams.pop_front()` 有数据则截断为 `min(len, data.len())` 返回 `Data((data, src, domain))`；`opts.nonblock` 返回 `EAGAIN`；否则 `Block`。`recv_udp` 对 `Block` 调 `block_retry()`；`Data` 非空时 `copy_to_user`，再按 `src_ptr != 0` 调用 `put_sockaddr`，`wake_net(); yield_now(); Ok(data.len())`。
- `tcp_send_bytes(token,data)`：空数据 `Ok(0)`；`with_net` 中不存在 `ENOTSOCK`、UDP `EOPNOTSUPP`、未连接 `ENOTCONN`、`write_closed` `EPIPE`、无 `peer` `ENOTCONN`、peer 不存在/`!endpoint_alive(peer)` `EPIPE`；`free = TCP_RX_LIMIT - peer.rx.len()`；`free == 0` 时 `nonblock → EAGAIN` 否则 `Ok(None)`；否则写入 `min(data.len(), free)` 字节到 `peer.rx`，`Some(count)` 后 `wake_net(); yield_now(); Ok(count)`，`None` 时 `block_retry()`。
- `do_tcp_send(token,buf,len)`：`len == 0 → Ok(0)`；`request = min(len, 256*1024)`；分配 `vec![0; request]` 并 `copy_from_user`；调用 `tcp_send_bytes`（单次调用最多处理 256 KiB）。
- `tcp_recv_state(token,len)`：`with_net` 中不存在 `ENOTSOCK`、非 TCP `EOPNOTSUPP`、`listening` 或 `!connected` `ENOTCONN`、`read_closed` 返回 `Data(Vec::new())`；`rx` 非空时返回截取 `min(len, rx.len())` 并 drain 的 `Data`；否则检查 `peer`（无 `ENOTCONN`）及 `peer_open = endpoint_alive(peer) && peer exists && !peer.write_closed`；`!peer_open` 返回 `Data(Vec::new())`；`nonblock → EAGAIN`，否则 `Block`。`do_tcp_recv` 对 `Block` 调 `block_retry()`；`Data` 非空 `copy_to_user`，`wake_net(); yield_now(); Ok(data.len())`。

## 公开 `pub(crate)` 辅助函数（供 `fs::fd` 使用）

```rust
pub(crate) fn socket_read(token: usize, buf: usize, len: usize) -> SyscallResult;
pub(crate) fn socket_write(token: usize, buf: usize, len: usize) -> SyscallResult;
pub(crate) fn socket_select_ready(token: usize, want_read: bool, want_write: bool) -> (bool, bool);
pub(crate) fn socket_fcntl_flags(token: usize) -> isize;
pub(crate) fn socket_set_flags(token: usize, arg: usize);
```

- `socket_read`：查 `socket_proto(token)?`；UDP 调用 `recv_udp(token, buf, len, 0, 0)`（不写来源地址）；TCP 调用 `do_tcp_recv(token, buf, len)`；返回读取字节数或错误。
- `socket_write`：查 `socket_proto(token)?`；UDP 调用 `do_udp_send(token, buf, len, None)`；TCP 调用 `do_tcp_send(token, buf, len)`；返回写入字节数或错误。
- `socket_select_ready`：`net::with_net` 中返回 `(want_read && socket_readable(state, token), want_write && socket_writable(state, token))`；供 `fs::fd::select_ready` 与 `poll_revents` 使用；token 不存在时 `socket_readable`/`socket_writable` 均返回 `true`。
- `socket_fcntl_flags`：`net::with_net` 中读取 `sockets[token].opts.flags as isize`，缺失返回 `0`；对应 `F_GETFL`。
- `socket_set_flags`：`net::with_net` 中若 token 存在，写 `opts.flags = arg` 并设置 `opts.nonblock = (arg & O_NONBLOCK) != 0`（`O_NONBLOCK=0x800`）；对应 `F_SETFL`。

## socket 系统调用语义

### 生命周期与连接

- **`socket_impl`**（`args[0]=domain,args[1]=type,args[2]=protocol`）：`domain` 必须 `AF_INET`/`AF_INET6` 否则 `EAFNOSUPPORT`；`type & 0xf`：`1 → Tcp`、`2 → Udp`，其他 `EOPNOTSUPP`；`protocol` 为 0 或对应协议号（TCP 6、UDP 17）否则 `EPROTONOSUPPORT`。在 `with_net` 中 `prune_dead`、`alloc_token`、插入 `Socket::new(proto,domain)`，并调用 `fd::alloc_current(FileObject::Socket(token))`；fd 分配失败移除该 token 并返回错误；成功返回 fd。
- **`bind_impl`**（`fd, addr, addrlen`）：`parse_sockaddr`；`socket_token`；`with_net` 中 `prune_dead`，取 socket `domain`；`port = addr.port`，0 时 `alloc_port()`；`local = addr` 设端口后 `converted(domain)`；写 `socket.local`、`bound=true`；返回 `0`。不做地址合法性/权限检查。
- **`listen_impl`**（`fd, backlog` 忽略）：`socket_token`；`with_net` 中 `prune_dead`；要求 `proto == Tcp` 否则 `EOPNOTSUPP`；已 `listening` 返回 `EINVAL`；`local.port == 0` 时 `alloc_port()`；写回端口、`bound=true`、`listening=true`；返回 `0`。
- **`accept_impl`**（`fd, addr_ptr, addrlen_ptr, flags`，202/242 共用；`flags` 忽略）：`socket_token`；`with_net` 中 `prune_dead`，要求 `listening` 否则 `EINVAL`；`socket.pending.pop_front()`：无连接时若 `opts.nonblock` 返回 `EAGAIN`，否则返回 `Ok(None)` 并调用 `block_retry()`；有 `server_token` 时取该 socket 的 `remote`（缺失回退 `SockAddr::loopback(domain,0)`）与 `domain`。在锁外调用 `fd::alloc_current(FileObject::Socket(server_token))`（失败从 `with_net` 移除该 token 并返回错误）；`addr_ptr != 0` 时 `put_sockaddr`；`wake_net(); yield_now();` 返回新 fd。
- **`connect_impl`**（`fd, dest_addr, addrlen`）：`parse_sockaddr` 得 `dest`；`socket_token`；`with_net` 中 `prune_dead`；已 `connected` 返回 `EISCONN`。
  - UDP：`local.port == 0` 时 `alloc_port`；`remote = dest.converted(domain)`；写回 `local.port`、`bound=true`；若 `local.is_any()` 置 `local = SockAddr::loopback(domain, port)`；置 `remote=Some(remote)`、`connected=true`；外层 `wake_net(); yield_now(); Ok(0)`。
  - TCP：在 `sockets` 中查找 `proto==Tcp && listening && local.port == dest.port && process::has_pipe_writer(token)` 的监听者，无则 `ECONNREFUSED`；取监听者 `listener_token, listener_domain`；客户端端口 0 时 `alloc_port`；`client_local = SockAddr::loopback(domain, local_port)`、`client_remote = dest.converted(domain)`；分配新 `server_token` 并插入 `Socket::new(Tcp, listener_domain)`，服务器端设置 `local = SockAddr::loopback(listener_domain, dest.port)`、`remote = Some(client_local.converted(listener_domain))`、`bound=true`、`connected=true`、`peer = Some(client_token)`；客户端设置 `local=client_local`、`bound=true`、`remote=Some(client_remote)`、`connected=true`、`peer=Some(server_token)`；将 `server_token` 推入监听者 `pending`；外层 `wake_net(); yield_now(); Ok(0)`。
- **`getsockname_impl`**（`fd, addr_ptr, addrlen_ptr`）：`socket_token`；`with_net` 取 `local`/`domain`；`put_sockaddr`；返回 `0`。
- **`getpeername_impl`**：`socket_token`；`with_net` 要求 `remote` 为 `Some` 否则 `ENOTCONN`；`put_sockaddr` 写远端；返回 `0`。
- **`shutdown_impl`**（`fd, how`）：`how > 2 → EINVAL`；`socket_token`；`with_net` 中 `how 0|2` 置 `read_closed=true` 并清空 `rx`，`how 1|2` 置 `write_closed=true`；返回 `0`。完成后 `wake_net()`；不单独修改对端状态（对端通过 `endpoint_alive`/peer 状态观察）。

### 数据发送/接收与选项

- **`sendto_impl`**（`fd, buf, len, flags 忽略, dest_ptr, addr_len`）：`socket_token`、`socket_proto`；`dest = if dest_ptr != 0 { Some(parse_sockaddr(dest_ptr, addr_len)?) } else { None }`；UDP 调用 `do_udp_send(token, buf, len, dest)`；TCP 若 `dest.is_some()` 返回 `EISCONN`，否则 `do_tcp_send(token, buf, len)`。
- **`recvfrom_impl`**（`fd, buf, len, flags 忽略, src_ptr, len_ptr`）：`socket_token`、`socket_proto`；UDP 调用 `recv_udp(token, buf, len, src_ptr, len_ptr)`；TCP 调用 `do_tcp_recv(token, buf, len)`（忽略来源地址参数）。
- **`setsockopt_impl`**（`fd, level, option, value_ptr, len`）：`socket_token`；`len > 0` 时从 `value_ptr` 拷贝 `min(len,4)` 到 4 字节缓冲（余下为零）并解释为 `i32 LE`（失败 `EFAULT`）；`with_net` 中若 socket 缺失 `ENOTSOCK`；匹配 `(1,2)` 设 `reuseaddr = value != 0`、`(1,7)` 设 `sndbuf = value`、`(1,8)` 设 `rcvbuf = value`、`(6,1)` 设 `nodelay = value != 0`、`(41,26)` 设 `v6only = value != 0`；其他忽略；返回 `0`。
- **`getsockopt_impl`**（`fd, level, option, value_ptr, len_ptr`）：`socket_token`；`len_ptr == 0 → EFAULT`；读用户 `u32 user_len`（`EFAULT`）；`with_net` 取 socket（缺失 `ENOTSOCK`）生成 `(data, actual)`：`(1,2)` 返回 `reuseaddr` 的 `i32`（4 字节）；`(1,7)`/`(1,8)` 返回 `sndbuf`/`rcvbuf > 0 ? 值 : DEFAULT_SOCKBUF`（4 字节）；`(6,1)` 返回 `nodelay` `i32`；`(6,2)` 固定 `65495i32`；`(6,11)` 返回 `vec![0; min(max(user_len,4),256)]` 且 `actual=size`；`(6,13)` 返回 `b"reno\0"` 且 `actual=5`；`(41,26)` 返回 `v6only` `i32`；其他返回 `vec![0; min(user_len,64)]` 且 `actual=size`；锁外拷贝 `min(user_len, data.len())` 字节到 `value_ptr`（失败 `EFAULT`），写回 `actual as u32`；返回 `0`。

### `sendmsg` / `recvmsg`

常量：`MSGHDR_SIZE = 56`、`IOV_SIZE = 16`；私有 `read_iovs`/`read_msghdr`/`gather_iov_data`/`scatter_iov_data`/`write_msghdr`/`recv_sockaddr`/`send_data_to_socket`。`msghdr` 布局：`name_ptr` 偏移 0（`u64 LE`）、`name_len` 偏移 8（`u32 LE`）、`iov_ptr` 偏移 16（`u64 LE`）、`iov_len` 偏移 24（`u64 LE`）、`msg_flags` 写回偏移 48（`i32 LE`）。

- `read_iovs(iov_ptr, iov_len)`：`iov_len == 0` 返回空；`iov_ptr == 0 || iov_len > 1024 → EINVAL`；逐项读 16 字节 `(base: u64 LE, len: u64 LE)`，偏移溢出 `EINVAL`、读取失败 `EFAULT`。
- `read_msghdr(ptr)`：`ptr == 0 → EFAULT`；拷贝 56 字节。
- `gather_iov_data(iovs, limit)`：按 `u64` 累加各段长度（`checked_add` 溢出 `EMSGSIZE`），总和 `> limit → EMSGSIZE`；按段分配并 `copy_from_user` 后拼接（初始容量 `min(total, 256*1024)`）。
- `scatter_iov_data(iovs, data)`：按段 `copy_to_user` 写入，`count = min(len, data.len()-offset)`，写完或遇到失败（`EFAULT`）停止。
- `recv_sockaddr(raw, src, domain)`：取 `name_ptr/initial_len`；`src == None` 返回 `0`；`name_ptr == 0 || initial_len == 0` 返回 `0`；否则格式化 `src`，拷贝 `min(initial_len, actual)` 字节（`EFAULT`），返回 `actual as u32`。
- `send_data_to_socket(token, proto, data, dest)`：UDP → `udp_send_bytes`；TCP 若 `dest.is_some()` 返回 `EISCONN`，否则 `tcp_send_bytes`。
- **`sendmsg_impl`**（`fd, msg_ptr`）：`socket_token`、`socket_proto`；`read_msghdr`；解析 `name_ptr/name_len/iov_ptr/iov_len`；`limit = UDP { UDP_MAX_PAYLOAD } else { 256*1024 }`；`read_iovs`、`gather_iov_data`；`dest = if name_ptr != 0 && name_len > 0 { Some(parse_sockaddr(name_ptr, name_len)?) } else { None }`；调用 `send_data_to_socket`。忽略控制消息与 `msg_flags`。
- **`recvmsg_impl`**（`fd, msg_ptr`）：`socket_token`、`socket_proto`、`read_msghdr`；`read_iovs`；`total` 为各段长度 `checked_add` 之和（溢出 `EMSGSIZE`）；UDP 调 `udp_recv_state(token,total)`，`Block → block_retry()`，`Data((data,src,domain))` 时 `scatter_iov_data`、`recv_sockaddr`、`write_msghdr(msg_ptr,name_len,0)`、`wake_net(); yield_now(); Ok(data.len())`；TCP 调 `tcp_recv_state(token,total)`，`Block → block_retry()`，`Data(data)` 时 `scatter_iov_data`，从 `with_net` 取 `remote/domain`（缺失回退 `(None, AF_INET)`），`recv_sockaddr`、`write_msghdr`、`wake_net(); yield_now(); Ok(data.len())`。不填充控制消息/`msg_controllen`。

## 锁、所有权与零成本

- 全局网络状态 `NET`（见 `mod.md`）由 `net::with_net` 锁定；闭包内可进入 `TASK_MANAGER`（`has_pipe_writer`、`fd::alloc_current`、`prune_dead` -> `wake_net`）以及 `FdTable.slots`（经 task 锁）；当前 `net` 路径不调用 `with_vfs` 或进入 `SharedSpace`，锁序为 `NET -> TASK_MANAGER -> FdTable`，不形成 `NET -> VFS`。`socket_token`/`socket_select_ready`/`socket_fcntl_flags` 等在锁外经 `fd::current_object` 取得对象再进入 `NET`；调用方 `fs::fd` 不在持有 `FileDescription.inner` 时调用这些 net 辅助函数。
- `FileObject::Socket(token)` 持有 net token（`net::is_token`）；`socketpair` 由 `FileObject::SocketPair` 使用 VFS 管道队列，不占用 net token。socket fd 的读写/关闭/fcntl/poll 均由 `fs::fd` 统一分发到上述辅助函数，不存在 `net::api` 对 fd 操作的前置拦截。
- 零成本：`dispatch` 为手工编译期 `match`；所有 socket 状态按 token 存于 `BTreeMap`，数据队列为 `VecDeque`/`Vec` 自有容器；无动态 trait 对象、无设备 DMA 访问、无运行时系统调用表。
