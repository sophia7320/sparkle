# `kernel::net::api`

源文件：`net/api.rs`。不使用 `#[syscall_api]` 宏，手工实现分派与 socket/pselect 处理。

## 分派入口

```rust
pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>;
```

- 仅匹配集合 `{25, 57, 63, 64, 72, 157, 165, 198, 200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 242}`；其他编号返回 `None`。
- 编号映射：`25 => fcntl_impl(args)`、`57 => close_impl(args)`、`63 => read_impl(args)`、`64 => write_impl(args)`、`72 => Some(pselect6_impl(args))`、`157 => Some(setsid_impl(args))`、`165 => Some(getrusage_impl(args))`、`198 => Some(socket_impl(args))`、`200 => Some(bind_impl(args))`、`201 => Some(listen_impl(args))`、`202 | 242 => Some(accept_impl(args))`、`203 => Some(connect_impl(args))`、`204 => Some(getsockname_impl(args))`、`205 => Some(getpeername_impl(args))`、`206 => Some(sendto_impl(args))`、`207 => Some(recvfrom_impl(args))`、`208 => Some(setsockopt_impl(args))`、`209 => Some(getsockopt_impl(args))`、`210 => Some(shutdown_impl(args))`、`211 => Some(sendmsg_impl(args))`、`212 => Some(recvmsg_impl(args))`。
- 对 `25/57/63/64`，处理函数返回 `Option<SyscallResult>`；仅当 fd 是 net socket token（`FdKind::Socket { write_id, .. }` 且 `net::is_token(write_id)`）时返回 `Some`，否则返回 `None` 让后续 `fs::api` 处理（包括 socketpair 的管道 socket 与普通文件/管道 fd）。fd 不存在时这些函数返回 `Some(Err(Errno::EBADF))`。

## 内部辅助契约

- `current_fd_kind(fd) -> Option<FdKind>`：当前进程 fd 槽克隆；无当前进程/不存在为 `None`。
- `net_token_of(kind: &FdKind) -> Option<usize>`：仅 `FdKind::Socket { write_id, .. }` 且 `net::is_token(*write_id)` 返回 `Some(*write_id)`。
- `current_net_token(fd) -> Result<Option<usize>, Errno>`：fd 不存在/无当前进程 `Err(EBADF)`；非 net socket `Ok(None)`；net socket `Ok(Some(token))`。
- `socket_token(fd) -> Result<usize, Errno>`：无 net socket token `ENOTSOCK`。
- `socket_proto(token) -> Result<Proto, Errno>`：`NetState.sockets` 不存在 `ENOTSOCK`。
- `yield_now()`：置当前进程 `resched = true`。
- `block_retry_until(deadline_ms: u64) -> SyscallResult`：当前 pid 不存在 `EINVAL`；置当前进程 `state = ProcState::WaitingFutex`、`futex_addr = net::WAKE_ID`、`futex_deadline_ms = deadline_ms`；对保存的 `ctx` 调用 `rewind_sepc(4)` 使唤醒后重新执行该 syscall；返回 `Ok(0)`。`deadline_ms == 0` 表示无超时。`block_retry()` 等价 `block_retry_until(0)`。当前不再读写 `NetState.wait_args`；重试重入时直接使用保存的寄存器现场重新执行 syscall（`dispatch` 不再改写 `args[0]`）。
  - 阻塞重试流程：`finish_syscall` 处理非 `Runnable` 的当前进程并切换走；`wake_net()`（网络事件/管道事件 `notify_pipe_event` 或 send/recv/connect 事件）唤醒 `WaitingFutex + WAKE_ID` 任务，进程恢复已回退到 syscall 指令的 `ctx` 重新执行；`wake_net` 不覆盖返回寄存器（`futex_wake_addr` 对 `WAKE_ID` 特殊处理）；定时器到期由 `expire_timers_locked` 将 `WAKE_ID` 的等待者置 `Runnable`（不写 `ETIMEDOUT`，由 pselect6 重跑后按 poll deadline 返回 0）；被信号打断时 `interrupt_blocked_proc` 撤销 `rewind_sepc(4)` 并写入 `EINTR`。
- `copy_from_user`/`copy_to_user` 包装 `crate::mm::{copy_from_user, copy_to_user}`，失败透传 `EFAULT`。
- `parse_sockaddr(addr: usize, len: usize) -> Result<SockAddr, Errno>`：`addr == 0` → `EFAULT`；`len < 2` → `EINVAL`；读 family `u16` LE：`AF_INET` 要求 `len >= 16`，读 16 字节，`port = u16::from_be_bytes(raw[2..4])`，地址 `raw[4..8]` 放 `addr[..4]`；`AF_INET6` 要求 `len >= 28`，读 28 字节，`port = u16::from_be_bytes(raw[2..4])`，地址 `raw[8..24]` 到 `addr[..16]`；其他 `EAFNOSUPPORT`。
- `format_sockaddr(addr, domain) -> ([u8; 28], usize)`：`addr = addr.converted(domain)`；IPv4 编码 family LE、port BE、addr 4 字节在偏移 4，长度 16；其他按 IPv6 编码 family LE、port BE、addr 16 字节在偏移 8，长度 28。
- `put_sockaddr(addr_ptr, len_ptr, addr, domain) -> Result<(), Errno>`：`addr_ptr == 0` 直接 `Ok(())`；`len_ptr == 0` → `EFAULT`；读取用户 `u32` `user_len`（LE）作为缓冲长度；`count = min(user_len, actual)`，`count > 0` 时拷贝前 `count` 字节到 `addr_ptr`；写回实际长度 `actual as u32` 到 `len_ptr`。
- `endpoint_alive(state, token) -> bool`：`sockets` 含 token 且（`process::has_pipe_writer(token)` 或任一 listening socket 的 `pending` 含该 token）。
- `addr_matches(a,b)`：两边都转换为 IPv4 后比较前 4 字节。
- `select_udp_receiver(state, from, dest, src) -> Option<usize>`：候选为 `token != from`、`proto==Udp`、`bound`、`local.port == dest.port`、`has_pipe_writer(token)` 的 socket；优先选择 `connected` 且 `remote.port == src.port` 且 `addr_matches(remote,src)` 的；其次选择 `!connected && dgrams.is_empty()` 的；最后取第一个候选。
- `socket_readable(state, token)` / `socket_writable(state, token)` / `udp_send` / `tcp_send_bytes` 等内部语义见下节。

## 各处理函数语义

### socket 生命周期与连接

- **`socket_impl`**（`args[0]=domain,args[1]=type,args[2]=protocol`）：`domain` 必须 `AF_INET`/`AF_INET6` 否则 `EAFNOSUPPORT`；`type & 0xf`：`1 => Tcp`、`2 => Udp`，其他 `EOPNOTSUPP`；`protocol` 为 0 或对应协议号（TCP 6、UDP 17），否则 `EPROTONOSUPPORT`。在 `with_net` 中 `prune_dead`、`alloc_token`、插入 `Socket::new(proto,domain)`，分配 `FdKind::Socket{read_id:WAKE_ID,write_id:token}`；fd 分配失败则移除该 token 并返回错误；成功返回 fd。
- **`bind_impl`**（`args[0]=fd,args[1]=addr,args[2]=addrlen`）：`parse_sockaddr`；`socket_token`；`with_net` 中 `prune_dead`、取 socket.domain；`port = addr.port`，若为 0 则 `alloc_port()`；`local = SockAddr{...addr,port}.converted(domain)`；写 `socket.local`、`bound=true`；返回 `Ok(0)`。不做地址合法性/权限检查。
- **`listen_impl`**（`args[0]=fd,args[1]=backlog` 忽略）：要求 `proto == Tcp` 否则 `EOPNOTSUPP`；已 `listening` 返回 `EINVAL`；若 `local.port == 0` 则 `alloc_port()`；写回 `local.port`、`bound=true`、`listening=true`；返回 `Ok(0)`。
- **`accept_impl`**（`args[0]=fd,args[1]=addr_ptr,args[2]=addrlen_ptr,args[3]=flags` 忽略；`202` 与 `242` 共用）：`socket_token`；`with_net` 中 `prune_dead`；要求 `listening` 否则 `EINVAL`；从 `socket.pending.pop_front()` 取 `server_token`：无待接受连接时，若 `opts.nonblock` 返回 `EAGAIN`，否则返回 `Ok(None)` 触发 `block_retry()`；查到 `server_token` 对应 socket，`remote = socket.remote.unwrap_or_else(|| SockAddr::loopback(socket.domain,0))`、`domain = socket.domain`。在锁外用 `FdKind::Socket{read_id:WAKE_ID,write_id:server_token}` 分配新 fd（失败则移除该 `server_token` 并返回错误）；若 `addr_ptr != 0` 调 `put_sockaddr(addr_ptr,addrlen_ptr,remote,domain)`；`wake_net()`、`yield_now()`；返回 `Ok(new_fd)`。`accept` 与 `accept4` 相同，`flags` 不使用。
- **`connect_impl`**（`args[0]=fd,args[1]=dest_addr,args[2]=addrlen`）：`parse_sockaddr` 得 `dest`；`socket_token`；`with_net` 中 `prune_dead`；已 `connected` 返回 `EISCONN`。
  - UDP：若 `local.port==0` 分配端口；`remote = dest.converted(domain)`；写回 `local.port`、`bound=true`；若 `local.is_any()` 置 `local = SockAddr::loopback(domain, port)`；`remote=Some(remote)`、`connected=true`；完成后 `wake_net()`、`yield_now()`、`Ok(0)`。
  - TCP：在全部 socket 中查找满足 `proto==Tcp && listening && local.port == dest.port && process::has_pipe_writer(token)` 的监听者，无则 `ECONNREFUSED`；取监听者 `listener_token, listener_domain`；客户端本地端口 `port = client.local.port`（0 则 `alloc_port()`）；`client_local = SockAddr::loopback(domain, local_port)`、`client_remote = dest.converted(domain)`；分配新的 `server_token` 并插入服务器端 `Socket::new(Tcp, listener_domain)`：`local = SockAddr::loopback(listener_domain, dest.port)`、`remote = Some(client_local.converted(listener_domain))`、`bound=true`、`connected=true`、`peer = Some(client_token)`；客户端设置 `local=client_local,bound=true,remote=Some(client_remote),connected=true,peer=Some(server_token)`；把 `server_token` 推入监听者 `pending`；完成后 `wake_net()`、`yield_now()`、`Ok(0)`。
- **`getsockname_impl`**（fd, addr_ptr, addrlen_ptr）：`socket_token`；读 `socket.local` 与 `domain`；`put_sockaddr`；`Ok(0)`。
- **`getpeername_impl`**：要求 `socket.remote` 为 `Some` 否则 `ENOTCONN`；`put_sockaddr` 写远端；`Ok(0)`。
- **`shutdown_impl`**（`args[0]=fd,args[1]=how`）：`how > 2` → `EINVAL`；`socket_token`；`with_net` 中修改 socket：`how 0|2` 置 `read_closed=true` 并清空 `rx`；`how 1|2` 置 `write_closed=true`；`wake_net()`；`Ok(0)`。不唤醒对端独立状态。

### socket fd 的 read/write/close/fcntl 拦截

- **`read_impl(args) -> Option<SyscallResult>`**（fd, buf, len）：`current_net_token(fd)`：`Err(e)` → `Some(Err(e))`；`Ok(None)` → `None`（交由 fs）；`Ok(Some(token))`：`socket_proto(token)`（错误 → `Some(Err)`）；UDP 调用 `recv_udp(token, buf, len, 0, 0)`；TCP 调用 `do_tcp_recv(token, buf, len)`；返回 `Some(result)`。
- **`write_impl(args) -> Option<SyscallResult>`**（fd, buf, len）：同上；UDP 调用 `do_udp_send(token, buf, len, None)`；TCP 调用 `do_tcp_send(token, buf, len)`。
- **`fcntl_impl(args) -> Option<SyscallResult>`**（fd, cmd, arg）：`current_net_token(fd)` 返回 `Err` → `Some(Err)`；`Ok(None)` → `None`；`Ok(Some(token))`：`cmd 0 | 1030` → `None`（交由 fs 执行 dup）；`cmd 3` → `Some(Ok(socket.opts.flags as isize))`；`cmd 4` → 设置 `socket.opts.flags = arg`、`nonblock = (arg & 0x800) != 0`，`Some(Ok(0))`；其他 → `Some(Ok(0))`。
- **`close_impl(args) -> Option<SyscallResult>`**（fd）：`current_fd_kind(fd)?` 为 `None` 时返回 `None`；`net_token_of(&kind)?` 为 `None`（非 net socket）返回 `None`；否则在当前进程 `close_fd(fd)`，失败 `Some(Err(EBADF))`；若 `!process::has_pipe_writer(token)` 在 `with_net` 中移除该 socket；`wake_net()`；`Some(Ok(0))`。

### 可读/可写判定与数据路径

- **`socket_readable(state, token) -> bool`**：token 不存在返回 true；TCP：`read_closed` → true；`listening` → `!pending.is_empty()`；`connected` → `!rx.is_empty()` 或 `peer.is_none()` 或 peer 不存在/`!endpoint_alive(peer)`/peer.write_closed；其他 false；UDP：`read_closed || !dgrams.is_empty()`。
- **`socket_writable(state, token) -> bool`**：token 不存在返回 true；TCP：`listening || write_closed` → false；`!connected` → true；`connected`：`peer` 存在且 `endpoint_alive(peer)`，且 `peer.rx.len() < TCP_RX_LIMIT`；否则 false；UDP：`!connected` → true；`remote == None` → true；`select_udp_receiver` 有接收者则要求 `receiver.dgrams.len() < UDP_RX_LIMIT`，无接收者 true。
- **`udp_send(token, data, dest) -> Result<Option<()>, Errno>`**：`with_net` 中 `prune_dead`；socket 不存在 `ENOTSOCK`；非 UDP `EOPNOTSUPP`；`write_closed` → `EPIPE`；`dest = dest.map(converted(domain)).or(remote).ok_or(EDESTADDRREQ)`；`local_port = local.port or alloc_port`；`src = local.is_any() ? loopback(domain,local_port) : local(port=local_port).converted(domain)`；更新 `socket.local=src, bound=true`；`select_udp_receiver` 无接收者返回 `Ok(Some(()))`（静默丢弃）；接收者 `dgrams.len() >= UDP_RX_LIMIT` 时：nonblock 返回 `EAGAIN`，否则返回 `Ok(None)`（阻塞）；否则向接收者 `dgrams.push_back(Datagram{data, src})`，返回 `Ok(Some(()))`。
  - **`udp_send_bytes`**：`data.len() > UDP_MAX_PAYLOAD` → `EMSGSIZE`；`udp_send` 为 `Some` 时 `wake_net(); yield_now(); Ok(len)`，`None` 时 `block_retry()`。
  - **`do_udp_send`**（token, buf, len, dest）：`len > UDP_MAX_PAYLOAD` → `EMSGSIZE`；分配 `vec![0; len]`，`len > 0` 时 `copy_from_user(buf, &mut data)`；`udp_send_bytes`。
- **`udp_recv_state(token, len)`**：`with_net` 中 `prune_dead`；socket 不存在 `ENOTSOCK`；非 UDP `EOPNOTSUPP`；`read_closed` 返回 `Data((Vec::new(), SockAddr::any(domain), domain))`；`dgrams.pop_front()` 有数据则截断为 `min(len,data.len())` 并返回 `Data((data, src, domain))`；`opts.nonblock` → `EAGAIN`；否则返回 `Block`。
  - **`recv_udp`**：`udp_recv_state`；`Block` → `block_retry()`；`Data` 非空数据时 `copy_to_user(buf,&data)`；`src_ptr != 0` 时 `put_sockaddr(src_ptr,len_ptr,src,domain)`；`wake_net(); yield_now(); Ok(data.len())`。注意 `recv_udp` 支持 `src_ptr`/`len_ptr`（`recvfrom`），`read` 传 0。
- **`tcp_send_bytes(token, data)`**：`data.is_empty()` → `Ok(0)`；`with_net` 中检查 socket 存在 `ENOTSOCK`、UDP 返回 `EOPNOTSUPP`、未连接 `ENOTCONN`、`write_closed` `EPIPE`、取 `peer`（`ENOTCONN`）并检查 `endpoint_alive(state,peer)` 否则 `EPIPE`；取 peer socket（不存在 `EPIPE`），`free = TCP_RX_LIMIT - peer.rx.len()`；`free == 0` 时 `nonblock` → `EAGAIN`，否则 `Ok(None)`；`count = min(data.len(), free)`，把 `data[..count]` 追加到 `peer.rx`，返回 `Ok(Some(count))`。`Some(count)` → `wake_net(); yield_now(); Ok(count)`；`None` → `block_retry()`。
  - **`do_tcp_send`**（token,buf,len）：`len==0` → `Ok(0)`；`request = min(len, 256*1024)`；分配 `vec![0; request]` 并 `copy_from_user(buf, &mut data)`（只复制请求上限）；`tcp_send_bytes(token, data)`。一次调用最多处理/返回 256 KiB。
- **`tcp_recv_state(token, len)`**：`with_net` 中检查 socket 存在 `ENOTSOCK`、非 TCP `EOPNOTSUPP`、`listening` → `ENOTCONN`、`!connected` → `ENOTCONN`、`read_closed` → `Data(Vec::new())`；若 `rx` 非空返回 `Data`（截取 `min(len,rx.len())` 并从 `rx` drain）；否则取 `peer`（`ENOTCONN`），`peer_open = endpoint_alive(state,peer) && peer exists && !peer.write_closed`；`!peer_open` → `Data(Vec::new())`；`nonblock` → `EAGAIN`；否则 `Block`。
  - **`do_tcp_recv`**：`tcp_recv_state`；`Block` → `block_retry()`；`Data` 非空时 `copy_to_user(buf,&data)`；`wake_net(); yield_now(); Ok(data.len())`。
- **`sendto_impl`**（fd,buf,len,flags,addr_ptr,addr_len）：`socket_token`、`socket_proto`；`dest = if addr_ptr != 0 { Some(parse_sockaddr(addr_ptr,addr_len)?) } else { None }`；UDP → `do_udp_send(token,buf,len,dest)`；TCP：`dest.is_some()` → `EISCONN`，否则 `do_tcp_send(token,buf,len)`。`args[3]` flags 忽略。
- **`recvfrom_impl`**（fd,buf,len,flags,src_ptr,len_ptr）：`socket_token`、`socket_proto`；UDP → `recv_udp(token,buf,len,src_ptr,len_ptr)`；TCP → `do_tcp_recv(token,buf,len)`（忽略 src 参数）。
- **`setsockopt_impl`**（fd,level,opt,value_ptr,len）：`socket_token`；若 `len > 0`，从 `value_ptr` 复制 `min(len,4)` 字节到 4 字节缓冲（不足部分 0）解释为 `i32` LE；`with_net` 中若 socket 不存在 `ENOTSOCK`；匹配：`(1,2)` 设 `reuseaddr = value!=0`；`(1,7)` 设 `sndbuf = value`；`(1,8)` 设 `rcvbuf = value`；`(6,1)` 设 `nodelay = value!=0`；`(41,26)` 设 `v6only = value!=0`；其他忽略；返回 `Ok(0)`。
- **`getsockopt_impl`**（fd,level,opt,value_ptr,len_ptr）：`socket_token`；`len_ptr == 0` → `EFAULT`；读用户 `u32 user_len`；`with_net` 中取 socket（不存在 `ENOTSOCK`），生成 `(data, actual)`：
  - `(1,2)` → `reuseaddr ? 1i32 : 0`（4 字节 LE）；
  - `(1,7)` / `(1,8)` → `sndbuf > 0 ? sndbuf : DEFAULT_SOCKBUF` / `rcvbuf > 0 ? rcvbuf : DEFAULT_SOCKBUF`；
  - `(6,1)` → `nodelay ? 1 : 0`；
  - `(6,2)` → 固定 `65495i32`；
  - `(6,11)` → `vec![0u8; min(max(user_len,4),256)]`，`actual = size`；
  - `(6,13)` → `b"reno\0"`，`actual = 5`；
  - `(41,26)` → `v6only ? 1 : 0`；
  - 其他 → `vec![0u8; min(user_len,64)]`，`actual = size`。
  在锁外拷贝 `count = min(user_len, data.len())` 字节（`count > 0`）到 `value_ptr`；写回 `actual as u32` 到 `len_ptr`；返回 `Ok(0)`。

### 消息接口（`sendmsg`/`recvmsg`）

常量：`MSGHDR_SIZE = 56`、`IOV_SIZE = 16`。

- 私有 `read_iovs(iov_ptr, iov_len) -> Result<Vec<(usize,usize)>, Errno>`：`iov_len == 0` 返回空；`iov_ptr == 0 || iov_len > 1024` → `EINVAL`；逐项读 16 字节（base `u64` LE、len `u64` LE）；偏移溢出 `EINVAL`，读用户失败 `EFAULT`。
- 私有 `read_msghdr(ptr) -> Result<[u8;56], Errno>`：`ptr == 0` → `EFAULT`；拷贝 56 字节。
- `msghdr` 字段偏移：`name_ptr` 在 `[0..8]` (`u64` LE)，`name_len` 在 `[8..12]` (`u32` LE)，`iov_ptr` 在 `[16..24]`，`iov_len` 在 `[24..32]`；`write_msghdr(ptr, name_len: u32, flags: i32)` 写 `name_len` 到 `ptr+8`、`flags` 到 `ptr+48`。
- 私有 `gather_iov_data(iovs, limit) -> Result<Vec<u8>, Errno>`：累加各段长度 `checked_add`（溢出 `EMSGSIZE`），总和 `> limit` → `EMSGSIZE`；按段分配 `len` 字节 `copy_from_user` 后 `extend_from_slice` 汇总；初始容量提示 `min(total, 256*1024)`。
- 私有 `scatter_iov_data(iovs, data) -> Result<(), Errno>`：依次向各段 `copy_to_user(base, &data[offset..offset+count])`，`count = min(len, data.len()-offset)`，数据写完停止；写失败 `EFAULT`。
- 私有 `recv_sockaddr(raw, src, domain) -> Result<u32, Errno>`：`name_ptr = raw[0..8]`、`initial_len = raw[8..12]`；`src == None` 返回 `Ok(0)`；`name_ptr == 0 || initial_len == 0` 返回 `Ok(0)`；否则 `format_sockaddr(src,domain)`，拷贝 `min(initial_len,actual)` 字节到 `name_ptr`（失败 `EFAULT`），返回 `Ok(actual as u32)`。
- 私有 `send_data_to_socket(token, proto, data, dest)`：UDP → `udp_send_bytes(token,data,dest)`；TCP：`dest.is_some()` → `EISCONN`，否则 `tcp_send_bytes(token,data)`。
- **`sendmsg_impl`**（fd, msg_ptr）：`socket_token(token)?`、`socket_proto`；`read_msghdr`；解析 `name_ptr/name_len/iov_ptr/iov_len`；`limit = if proto==Udp { UDP_MAX_PAYLOAD } else { 256*1024 }`；`read_iovs`、`gather_iov_data(&iovs,limit)`；`dest = if name_ptr != 0 && name_len > 0 { Some(parse_sockaddr(name_ptr,name_len)?) } else { None }`；`send_data_to_socket(...)`。不传输 control 数据；flags 在 `msghdr` 内不处理。
- **`recvmsg_impl`**（fd, msg_ptr）：`socket_token`、`socket_proto`、`read_msghdr`；取 `iov_ptr/iov_len`，`read_iovs`；计算各段总长 `total`（溢出 `EMSGSIZE`）；按协议：
  - UDP：`udp_recv_state(token,total)?`；`Block` → `block_retry()`；`Data((data,src,domain))` → `scatter_iov_data(&iovs,&data)?`；`name_len = recv_sockaddr(&raw, Some(src), domain)?`；`write_msghdr(msg_ptr,name_len,0)`；`wake_net(); yield_now(); Ok(data.len())`。
  - TCP：`tcp_recv_state(token,total)?`；`Block` → `block_retry()`；`Data(data)` → `scatter_iov_data`；从 `NetState` 读当前 sock 的 `(remote, domain)`（缺失回退 `(None,AF_INET)`）；`name_len = recv_sockaddr(&raw, remote, domain)?`；`write_msghdr(msg_ptr,name_len,0)`；`wake_net(); yield_now(); Ok(data.len())`。
  - 不填充 `msg_controllen`/控制消息；`msg_iov` 超总长已在 recv state 处按 `len` 截断。

### poll、进程组、统计与杂项

- **`pselect6_impl`**（`args[0]=nfds,args[1]=readfds,args[2]=writefds,args[3]=exceptfds,args[4]=timeout_ptr,args[5]=sigmask` 未用）：
  - `nfds > 4096` → `EINVAL`；`words = nfds.div_ceil(64)`；timeout `timespec_to_ms(args[4])?`（`timespec_to_ms` 私有：`addr==0` → `Ok(None)`；读取 16 字节 `sec: i64 LE`、`nsec: i64 LE`；任一为负或 `nsec >= 1_000_000_000` → `EINVAL`；返回 `Some(sec*1000 + ceil(nsec/1e6))` 毫秒）；`read_bits`/`write_bits` 从用户位图读取（ptr 为 0 时全 0；`read_fdset` 按 `words*8` 字节读 `u64` LE）。
  - 检查 `current_pid_value().is_some()` 否则 `EINVAL`；`now = current_time_ms()`；`active = process::poll_wait_active()`；`deadline = if active { let stored = process::poll_wait_deadline_ms(); (stored != 0).then_some(stored) } else { timeout.map(|ms| now.saturating_add(ms)) }`（`None` 表示无超时；`active` 时沿用已保存 deadline，`stored==0` 为无限等待）。
  - 构造 `infos: Vec<FdInfo>`（`Invalid`/`Net(token)`/`PipeRead(id)`/`PipeWrite(id)`/`SocketPair{read_id,write_id}`/`Other`）针对 `fd in 0..nfds` 读取当前进程 fd 表：不存在 `Invalid`；`net_token_of(kind)` 为 `Some(token)` 则 `Net(token)`；否则 `FdKind::PipeRead(id)` → `PipeRead(id)`、`FdKind::PipeWrite(id)` → `PipeWrite(id)`、`FdKind::Socket{read_id,write_id}` → `SocketPair{read_id,write_id}`、其余 → `Other`。
  - 管道就绪闭包：`pipe_readable(id) = with_vfs(|vfs| vfs.pipe_poll(id)).flatten().is_some_and(|p| p.readable) || !process::has_pipe_writer(id)`；`pipe_writable(id) = !process::has_pipe_reader(id) || with_vfs(|vfs| vfs.pipe_poll(id)).flatten().is_some_and(|p| p.writable)`。
  - 在 `with_net` 中计算位图（此时会嵌套获取 `VFS` 与 `TASK_MANAGER` 锁，见顶层 README 锁顺序）：对每个 fd，若请求了 read/write 位：`Invalid` → 均 false；`Other` → `(want_read, want_write)`（请求即就绪）；`Net(token)` → `want_read && socket_readable(state,token)`、`want_write && socket_writable(state,token)`；`PipeRead(id)` → `(want_read && pipe_readable(id), false)`；`PipeWrite(id)` → `(false, want_write && pipe_writable(id))`；`SocketPair{read_id,write_id}` → `(want_read && pipe_readable(read_id), want_write && pipe_writable(write_id))`；分别置位 `read_out`/`write_out`，`ready` 按 fd 计数一次。
  - `expired = deadline.is_some_and(|d| now >= d)`；若 `ready > 0 || expired || timeout == Some(0)`：`active` 时调用 `process::clear_poll_wait()`；若 `read_ptr != 0` 写回 `read_out`、`write_ptr != 0` 写回 `write_out`、`except_ptr != 0` 写回全零位图（均 `write_fdset`，`words*8` 字节）；`ready > 0` 时 `yield_now()`；返回 `Ok(ready)`。
  - 否则若 `!active` 调用 `process::begin_poll_wait(deadline.unwrap_or(0))`，然后 `block_retry_until(deadline.unwrap_or(0))`（无超时 `deadline == None` 传 0）。唤醒后重入 `pselect6`，`active` 为真并按保存的 poll deadline 判断过期；`sigmask`、`except` 监控、fd 错误码均未实现；`exceptfds` 仅清零写回。当前 `NetState.select_deadlines` 与 `NetState.wait_args` 字段不再被 `pselect6`/`dispatch` 读写（保留为结构字段）。
- **`setsid_impl`**：返回 `current_pid_value().map(pid as isize).ok_or(Errno::ESRCH)`；不创建会话/进程组状态。`args` 未使用。
- **`getrusage_impl`**（`args[0]=who` 忽略，`args[1]=usage_ptr`）：`usage_ptr == 0` → `EFAULT`；向该地址拷贝 144 字节全零 `rusage`；`Ok(0)`。
- 零成本说明：`dispatch` 为编译期 `match`；`FdKind`/`Socket` 状态由全局 `NET` 锁保护，sockets 在 `BTreeMap` 中按 token 索引；发送/接收缓冲为 `Vec`/`VecDeque` 自有容器；无动态 trait 对象与设备 DMA 访问。
