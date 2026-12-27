//! Socket, poll, and loopback network system calls.

use alloc::vec;
use alloc::vec::Vec;

use crate::net::{
    self, AF_INET, AF_INET6, DEFAULT_SOCKBUF, Datagram, NetState, Proto, SockAddr, Socket,
    TCP_RX_LIMIT, UDP_MAX_PAYLOAD, UDP_RX_LIMIT,
};
use crate::syscall::{Errno, SyscallArgs, SyscallResult};
use crate::task::process::{self, FdKind};

const O_NONBLOCK: usize = 0x800;

enum FdInfo {
    Invalid,
    Net(usize),
    PipeRead(usize),
    PipeWrite(usize),
    SocketPair { read_id: usize, write_id: usize },
    Other,
}

pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult> {
    match num {
        25 | 57 | 63 | 64 | 72 | 157 | 165 | 198 | 200 | 201 | 202 | 203 | 204 | 205 | 206
        | 207 | 208 | 209 | 210 | 211 | 212 | 242 => {}
        _ => return None,
    }
    match num {
        25 => fcntl_impl(args),
        57 => close_impl(args),
        63 => read_impl(args),
        64 => write_impl(args),
        72 => Some(pselect6_impl(args)),
        157 => Some(setsid_impl(args)),
        165 => Some(getrusage_impl(args)),
        198 => Some(socket_impl(args)),
        200 => Some(bind_impl(args)),
        201 => Some(listen_impl(args)),
        202 | 242 => Some(accept_impl(args)),
        203 => Some(connect_impl(args)),
        204 => Some(getsockname_impl(args)),
        205 => Some(getpeername_impl(args)),
        206 => Some(sendto_impl(args)),
        207 => Some(recvfrom_impl(args)),
        208 => Some(setsockopt_impl(args)),
        209 => Some(getsockopt_impl(args)),
        210 => Some(shutdown_impl(args)),
        211 => Some(sendmsg_impl(args)),
        212 => Some(recvmsg_impl(args)),
        _ => None,
    }
}

fn current_fd_kind(fd: usize) -> Option<FdKind> {
    process::with_current_process(|proc| proc.get_fd(fd).cloned()).flatten()
}

fn net_token_of(kind: &FdKind) -> Option<usize> {
    match kind {
        FdKind::Socket { write_id, .. } if net::is_token(*write_id) => Some(*write_id),
        _ => None,
    }
}

fn current_net_token(fd: usize) -> Result<Option<usize>, Errno> {
    let kind = current_fd_kind(fd).ok_or(Errno::EBADF)?;
    Ok(net_token_of(&kind))
}

fn socket_token(fd: usize) -> Result<usize, Errno> {
    current_net_token(fd)?.ok_or(Errno::ENOTSOCK)
}

fn socket_proto(token: usize) -> Result<Proto, Errno> {
    net::with_net(|state| {
        state
            .sockets
            .get(&token)
            .map(|socket| socket.proto)
            .ok_or(Errno::ENOTSOCK)
    })
}

fn yield_now() {
    process::with_current_process(|proc| {
        proc.resched = true;
    });
}

fn block_retry_until(deadline_ms: u64) -> SyscallResult {
    if process::current_pid_value().is_none() {
        return Err(Errno::EINVAL);
    }
    process::with_current_process(|proc| {
        proc.state = process::ProcState::WaitingFutex;
        proc.futex_addr = net::WAKE_ID;
        proc.futex_deadline_ms = deadline_ms;
        if let Some(ctx) = proc.ctx.as_mut() {
            ctx.rewind_sepc(4);
        }
    });
    Ok(0)
}

fn block_retry() -> SyscallResult {
    block_retry_until(0)
}

fn copy_from_user(addr: usize, out: &mut [u8]) -> Result<(), Errno> {
    crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(addr), out)
}

fn copy_to_user(addr: usize, data: &[u8]) -> Result<(), Errno> {
    crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(addr), data)
}

fn read_u32_user(addr: usize) -> Result<u32, Errno> {
    let mut raw = [0u8; 4];
    copy_from_user(addr, &mut raw)?;
    Ok(u32::from_le_bytes(raw))
}

fn write_u32_user(addr: usize, value: u32) -> Result<(), Errno> {
    copy_to_user(addr, &value.to_le_bytes())
}

fn parse_sockaddr(addr: usize, len: usize) -> Result<SockAddr, Errno> {
    if addr == 0 {
        return Err(Errno::EFAULT);
    }
    if len < 2 {
        return Err(Errno::EINVAL);
    }
    let mut family_bytes = [0u8; 2];
    copy_from_user(addr, &mut family_bytes)?;
    let family = u16::from_le_bytes(family_bytes);
    match family {
        AF_INET => {
            if len < 16 {
                return Err(Errno::EINVAL);
            }
            let mut raw = [0u8; 16];
            copy_from_user(addr, &mut raw)?;
            let port = u16::from_be_bytes([raw[2], raw[3]]);
            let mut bytes = [0u8; 16];
            bytes[..4].copy_from_slice(&raw[4..8]);
            Ok(SockAddr {
                family,
                port,
                addr: bytes,
            })
        }
        AF_INET6 => {
            if len < 28 {
                return Err(Errno::EINVAL);
            }
            let mut raw = [0u8; 28];
            copy_from_user(addr, &mut raw)?;
            let port = u16::from_be_bytes([raw[2], raw[3]]);
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(&raw[8..24]);
            Ok(SockAddr {
                family,
                port,
                addr: bytes,
            })
        }
        _ => Err(Errno::EAFNOSUPPORT),
    }
}

fn format_sockaddr(addr: SockAddr, domain: u16) -> ([u8; 28], usize) {
    let addr = addr.converted(domain);
    let mut raw = [0u8; 28];
    if addr.family == AF_INET {
        raw[..2].copy_from_slice(&AF_INET.to_le_bytes());
        raw[2..4].copy_from_slice(&addr.port.to_be_bytes());
        raw[4..8].copy_from_slice(&addr.addr[..4]);
        (raw, 16)
    } else {
        raw[..2].copy_from_slice(&AF_INET6.to_le_bytes());
        raw[2..4].copy_from_slice(&addr.port.to_be_bytes());
        raw[8..24].copy_from_slice(&addr.addr);
        (raw, 28)
    }
}

fn put_sockaddr(addr_ptr: usize, len_ptr: usize, addr: SockAddr, domain: u16) -> Result<(), Errno> {
    if addr_ptr == 0 {
        return Ok(());
    }
    if len_ptr == 0 {
        return Err(Errno::EFAULT);
    }
    let user_len = read_u32_user(len_ptr)? as usize;
    let (raw, actual) = format_sockaddr(addr, domain);
    let count = core::cmp::min(user_len, actual);
    if count > 0 {
        copy_to_user(addr_ptr, &raw[..count])?;
    }
    write_u32_user(len_ptr, actual as u32)
}

fn socket_impl(args: &SyscallArgs) -> SyscallResult {
    let domain = args.args[0] as u16;
    let socket_type = args.args[1] as u32;
    let protocol = args.args[2] as u32;
    if domain != AF_INET && domain != AF_INET6 {
        return Err(Errno::EAFNOSUPPORT);
    }
    let proto = match socket_type & 0xf {
        1 => Proto::Tcp,
        2 => Proto::Udp,
        _ => return Err(Errno::EOPNOTSUPP),
    };
    if protocol != 0 && protocol != if proto == Proto::Tcp { 6 } else { 17 } {
        return Err(Errno::EPROTONOSUPPORT);
    }
    let fd = net::with_net(|state| -> Result<usize, Errno> {
        net::prune_dead(state);
        let token = state.alloc_token();
        state.sockets.insert(token, Socket::new(proto, domain));
        let kind = FdKind::Socket {
            read_id: net::WAKE_ID,
            write_id: token,
        };
        let allocated = process::with_current_process(|proc| proc.alloc_fd(kind));
        let result = match allocated {
            Some(Ok(fd)) => Ok(fd),
            Some(Err(err)) => Err(err),
            None => Err(Errno::EBADF),
        };
        if result.is_err() {
            state.sockets.remove(&token);
        }
        result
    })?;
    Ok(fd as isize)
}

fn bind_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr = parse_sockaddr(args.args[1], args.args[2])?;
    let token = socket_token(fd)?;
    net::with_net(|state| -> Result<(), Errno> {
        net::prune_dead(state);
        let domain = state
            .sockets
            .get(&token)
            .map(|socket| socket.domain)
            .ok_or(Errno::ENOTSOCK)?;
        let port = if addr.port == 0 {
            state.alloc_port()
        } else {
            addr.port
        };
        let mut local = addr;
        local.port = port;
        let local = local.converted(domain);
        let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
        socket.local = local;
        socket.bound = true;
        Ok(())
    })?;
    Ok(0)
}

fn listen_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let token = socket_token(fd)?;
    net::with_net(|state| -> Result<(), Errno> {
        net::prune_dead(state);
        let (proto, listening, port) = {
            let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
            (socket.proto, socket.listening, socket.local.port)
        };
        if proto != Proto::Tcp {
            return Err(Errno::EOPNOTSUPP);
        }
        if listening {
            return Err(Errno::EINVAL);
        }
        let port = if port == 0 { state.alloc_port() } else { port };
        let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
        socket.local.port = port;
        socket.bound = true;
        socket.listening = true;
        Ok(())
    })?;
    Ok(0)
}

fn accept_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let addr_ptr = args.args[1];
    let len_ptr = args.args[2];
    let token = socket_token(fd)?;
    let outcome = net::with_net(|state| -> Result<Option<(usize, SockAddr, u16)>, Errno> {
        net::prune_dead(state);
        let (listening, nonblock) = {
            let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
            (socket.listening, socket.opts.nonblock)
        };
        if !listening {
            return Err(Errno::EINVAL);
        }
        let next = state
            .sockets
            .get_mut(&token)
            .ok_or(Errno::ENOTSOCK)?
            .pending
            .pop_front();
        let Some(server_token) = next else {
            return if nonblock {
                Err(Errno::EAGAIN)
            } else {
                Ok(None)
            };
        };
        let socket = state.sockets.get(&server_token).ok_or(Errno::EINVAL)?;
        let remote = socket
            .remote
            .unwrap_or_else(|| SockAddr::loopback(socket.domain, 0));
        Ok(Some((server_token, remote, socket.domain)))
    })?;
    let Some((server_token, remote, domain)) = outcome else {
        return block_retry();
    };
    let kind = FdKind::Socket {
        read_id: net::WAKE_ID,
        write_id: server_token,
    };
    let allocated = process::with_current_process(|proc| proc.alloc_fd(kind));
    let new_fd = match allocated {
        Some(Ok(fd)) => fd,
        Some(Err(err)) => {
            net::with_net(|state| {
                state.sockets.remove(&server_token);
            });
            return Err(err);
        }
        None => {
            net::with_net(|state| {
                state.sockets.remove(&server_token);
            });
            return Err(Errno::EBADF);
        }
    };
    if addr_ptr != 0 {
        put_sockaddr(addr_ptr, len_ptr, remote, domain)?;
    }
    net::wake_net();
    yield_now();
    Ok(new_fd as isize)
}

fn connect_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let dest = parse_sockaddr(args.args[1], args.args[2])?;
    let token = socket_token(fd)?;
    net::with_net(|state| -> Result<(), Errno> {
        net::prune_dead(state);
        let (proto, domain, connected) = {
            let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
            (socket.proto, socket.domain, socket.connected)
        };
        if connected {
            return Err(Errno::EISCONN);
        }
        match proto {
            Proto::Udp => {
                let port = {
                    let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
                    socket.local.port
                };
                let port = if port == 0 { state.alloc_port() } else { port };
                let remote = dest.converted(domain);
                let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
                socket.local.port = port;
                socket.bound = true;
                if socket.local.is_any() {
                    socket.local = SockAddr::loopback(domain, port);
                }
                socket.remote = Some(remote);
                socket.connected = true;
                Ok(())
            }
            Proto::Tcp => {
                let listener = state
                    .sockets
                    .iter()
                    .find_map(|(&tok, socket)| {
                        (socket.proto == Proto::Tcp
                            && socket.listening
                            && socket.local.port == dest.port
                            && process::has_pipe_writer(tok))
                        .then_some((tok, socket.domain))
                    })
                    .ok_or(Errno::ECONNREFUSED)?;
                let (listener_token, listener_domain) = listener;
                let port = {
                    let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
                    socket.local.port
                };
                let local_port = if port == 0 { state.alloc_port() } else { port };
                let client_local = SockAddr::loopback(domain, local_port);
                let client_remote = dest.converted(domain);
                let server_token = state.alloc_token();
                let mut server = Socket::new(Proto::Tcp, listener_domain);
                server.local = SockAddr::loopback(listener_domain, dest.port);
                server.remote = Some(client_local.converted(listener_domain));
                server.bound = true;
                server.connected = true;
                server.peer = Some(token);
                state.sockets.insert(server_token, server);
                {
                    let client = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
                    client.local = client_local;
                    client.bound = true;
                    client.remote = Some(client_remote);
                    client.connected = true;
                    client.peer = Some(server_token);
                }
                let listener = state
                    .sockets
                    .get_mut(&listener_token)
                    .ok_or(Errno::ENOTSOCK)?;
                listener.pending.push_back(server_token);
                Ok(())
            }
        }
    })?;
    net::wake_net();
    yield_now();
    Ok(0)
}

fn getsockname_impl(args: &SyscallArgs) -> SyscallResult {
    let token = socket_token(args.args[0])?;
    let (addr, domain) = net::with_net(|state| -> Result<(SockAddr, u16), Errno> {
        let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
        Ok((socket.local, socket.domain))
    })?;
    put_sockaddr(args.args[1], args.args[2], addr, domain)?;
    Ok(0)
}

fn getpeername_impl(args: &SyscallArgs) -> SyscallResult {
    let token = socket_token(args.args[0])?;
    let (addr, domain) = net::with_net(|state| -> Result<(SockAddr, u16), Errno> {
        let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
        let remote = socket.remote.ok_or(Errno::ENOTCONN)?;
        Ok((remote, socket.domain))
    })?;
    put_sockaddr(args.args[1], args.args[2], addr, domain)?;
    Ok(0)
}

fn socket_readable(state: &NetState, token: usize) -> bool {
    let Some(socket) = state.sockets.get(&token) else {
        return true;
    };
    match socket.proto {
        Proto::Tcp => {
            if socket.read_closed {
                true
            } else if socket.listening {
                !socket.pending.is_empty()
            } else if socket.connected {
                if !socket.rx.is_empty() {
                    return true;
                }
                socket.peer.is_none_or(|peer| {
                    !endpoint_alive(state, peer)
                        || state
                            .sockets
                            .get(&peer)
                            .is_none_or(|peer| peer.write_closed)
                })
            } else {
                false
            }
        }
        Proto::Udp => socket.read_closed || !socket.dgrams.is_empty(),
    }
}

fn endpoint_alive(state: &NetState, token: usize) -> bool {
    state.sockets.contains_key(&token)
        && (process::has_pipe_writer(token)
            || state
                .sockets
                .values()
                .any(|socket| socket.listening && socket.pending.contains(&token)))
}

fn addr_matches(a: &SockAddr, b: &SockAddr) -> bool {
    let a = a.converted(AF_INET);
    let b = b.converted(AF_INET);
    a.addr[..4] == b.addr[..4]
}

fn select_udp_receiver(
    state: &NetState,
    from: usize,
    dest: SockAddr,
    src: SockAddr,
) -> Option<usize> {
    let candidates: Vec<usize> = state
        .sockets
        .iter()
        .filter_map(|(&token, socket)| {
            (token != from
                && socket.proto == Proto::Udp
                && socket.bound
                && socket.local.port == dest.port
                && process::has_pipe_writer(token))
            .then_some(token)
        })
        .collect();
    if let Some(&token) = candidates.iter().find(|&&token| {
        state.sockets.get(&token).is_some_and(|socket| {
            socket.connected
                && socket
                    .remote
                    .is_some_and(|remote| remote.port == src.port && addr_matches(&remote, &src))
        })
    }) {
        return Some(token);
    }
    if let Some(&token) = candidates.iter().find(|&&token| {
        state
            .sockets
            .get(&token)
            .is_some_and(|socket| !socket.connected && socket.dgrams.is_empty())
    }) {
        return Some(token);
    }
    candidates.into_iter().next()
}

fn socket_writable(state: &NetState, token: usize) -> bool {
    let Some(socket) = state.sockets.get(&token) else {
        return true;
    };
    match socket.proto {
        Proto::Tcp => {
            if socket.listening || socket.write_closed {
                false
            } else if !socket.connected {
                true
            } else {
                match socket.peer {
                    Some(peer) if endpoint_alive(state, peer) => state
                        .sockets
                        .get(&peer)
                        .is_some_and(|peer| peer.rx.len() < TCP_RX_LIMIT),
                    _ => false,
                }
            }
        }
        Proto::Udp => {
            if !socket.connected {
                return true;
            }
            let Some(remote) = socket.remote else {
                return true;
            };
            match select_udp_receiver(state, token, remote, socket.local) {
                Some(receiver) => state
                    .sockets
                    .get(&receiver)
                    .is_some_and(|socket| socket.dgrams.len() < UDP_RX_LIMIT),
                None => true,
            }
        }
    }
}

fn udp_send(token: usize, data: Vec<u8>, dest: Option<SockAddr>) -> Result<Option<()>, Errno> {
    net::with_net(|state| -> Result<Option<()>, Errno> {
        net::prune_dead(state);
        let (domain, local, remote, nonblock) = {
            let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
            if socket.proto != Proto::Udp {
                return Err(Errno::EOPNOTSUPP);
            }
            if socket.write_closed {
                return Err(Errno::EPIPE);
            }
            (
                socket.domain,
                socket.local,
                socket.remote,
                socket.opts.nonblock,
            )
        };
        let dest = dest
            .map(|addr| addr.converted(domain))
            .or(remote)
            .ok_or(Errno::EDESTADDRREQ)?;
        let local_port = if local.port == 0 {
            state.alloc_port()
        } else {
            local.port
        };
        let src = if local.is_any() {
            SockAddr::loopback(domain, local_port)
        } else {
            let mut src = local;
            src.port = local_port;
            src.converted(domain)
        };
        {
            let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
            socket.local = src;
            socket.bound = true;
        }
        let Some(receiver) = select_udp_receiver(state, token, dest, src) else {
            return Ok(Some(()));
        };
        let full = state
            .sockets
            .get(&receiver)
            .is_some_and(|socket| socket.dgrams.len() >= UDP_RX_LIMIT);
        if full {
            return if nonblock {
                Err(Errno::EAGAIN)
            } else {
                Ok(None)
            };
        }
        let Some(socket) = state.sockets.get_mut(&receiver) else {
            return Ok(Some(()));
        };
        socket.dgrams.push_back(Datagram { data, src });
        Ok(Some(()))
    })
}

enum RecvState<T> {
    Data(T),
    Block,
}

fn udp_send_bytes(token: usize, data: Vec<u8>, dest: Option<SockAddr>) -> SyscallResult {
    if data.len() > UDP_MAX_PAYLOAD {
        return Err(Errno::EMSGSIZE);
    }
    let len = data.len();
    match udp_send(token, data, dest)? {
        Some(()) => {
            net::wake_net();
            yield_now();
            Ok(len as isize)
        }
        None => block_retry(),
    }
}

fn do_udp_send(token: usize, buf: usize, len: usize, dest: Option<SockAddr>) -> SyscallResult {
    if len > UDP_MAX_PAYLOAD {
        return Err(Errno::EMSGSIZE);
    }
    let mut data = vec![0u8; len];
    if len > 0 {
        copy_from_user(buf, &mut data)?;
    }
    udp_send_bytes(token, data, dest)
}

fn udp_recv_state(token: usize, len: usize) -> Result<RecvState<(Vec<u8>, SockAddr, u16)>, Errno> {
    net::with_net(|state| {
        net::prune_dead(state);
        let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
        if socket.proto != Proto::Udp {
            return Err(Errno::EOPNOTSUPP);
        }
        if socket.read_closed {
            let domain = socket.domain;
            return Ok(RecvState::Data((Vec::new(), SockAddr::any(domain), domain)));
        }
        if let Some(datagram) = socket.dgrams.pop_front() {
            let count = core::cmp::min(len, datagram.data.len());
            let domain = socket.domain;
            let mut data = datagram.data;
            data.truncate(count);
            return Ok(RecvState::Data((data, datagram.src, domain)));
        }
        if socket.opts.nonblock {
            return Err(Errno::EAGAIN);
        }
        Ok(RecvState::Block)
    })
}

fn recv_udp(token: usize, buf: usize, len: usize, src_ptr: usize, len_ptr: usize) -> SyscallResult {
    let outcome = udp_recv_state(token, len)?;
    let RecvState::Data((data, src, domain)) = outcome else {
        return block_retry();
    };
    if !data.is_empty() {
        copy_to_user(buf, &data)?;
    }
    if src_ptr != 0 {
        put_sockaddr(src_ptr, len_ptr, src, domain)?;
    }
    net::wake_net();
    yield_now();
    Ok(data.len() as isize)
}

fn tcp_send_bytes(token: usize, data: Vec<u8>) -> SyscallResult {
    if data.is_empty() {
        return Ok(0);
    }
    let outcome = net::with_net(|state| -> Result<Option<usize>, Errno> {
        let (peer_token, nonblock) = {
            let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
            if socket.proto != Proto::Tcp {
                return Err(Errno::EOPNOTSUPP);
            }
            if !socket.connected {
                return Err(Errno::ENOTCONN);
            }
            if socket.write_closed {
                return Err(Errno::EPIPE);
            }
            let peer = socket.peer.ok_or(Errno::ENOTCONN)?;
            if !endpoint_alive(state, peer) {
                return Err(Errno::EPIPE);
            }
            (peer, socket.opts.nonblock)
        };
        let peer = state.sockets.get_mut(&peer_token).ok_or(Errno::EPIPE)?;
        let free = TCP_RX_LIMIT.saturating_sub(peer.rx.len());
        if free == 0 {
            return if nonblock {
                Err(Errno::EAGAIN)
            } else {
                Ok(None)
            };
        }
        let count = core::cmp::min(data.len(), free);
        peer.rx.extend(data[..count].iter().copied());
        Ok(Some(count))
    })?;
    match outcome {
        Some(count) => {
            net::wake_net();
            yield_now();
            Ok(count as isize)
        }
        None => block_retry(),
    }
}

fn do_tcp_send(token: usize, buf: usize, len: usize) -> SyscallResult {
    if len == 0 {
        return Ok(0);
    }
    let request = core::cmp::min(len, 256 * 1024);
    let mut data = vec![0u8; request];
    copy_from_user(buf, &mut data)?;
    tcp_send_bytes(token, data)
}

fn tcp_recv_state(token: usize, len: usize) -> Result<RecvState<Vec<u8>>, Errno> {
    net::with_net(|state| {
        let (peer, nonblock) = {
            let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
            if socket.proto != Proto::Tcp {
                return Err(Errno::EOPNOTSUPP);
            }
            if socket.listening {
                return Err(Errno::ENOTCONN);
            }
            if !socket.connected {
                return Err(Errno::ENOTCONN);
            }
            if socket.read_closed {
                return Ok(RecvState::Data(Vec::new()));
            }
            if !socket.rx.is_empty() {
                let count = core::cmp::min(len, socket.rx.len());
                let data: Vec<u8> = socket.rx.drain(..count).collect();
                return Ok(RecvState::Data(data));
            }
            (socket.peer.ok_or(Errno::ENOTCONN)?, socket.opts.nonblock)
        };
        let peer_open = endpoint_alive(state, peer)
            && state
                .sockets
                .get(&peer)
                .is_some_and(|socket| !socket.write_closed);
        if !peer_open {
            return Ok(RecvState::Data(Vec::new()));
        }
        if nonblock {
            return Err(Errno::EAGAIN);
        }
        Ok(RecvState::Block)
    })
}

fn do_tcp_recv(token: usize, buf: usize, len: usize) -> SyscallResult {
    let outcome = tcp_recv_state(token, len)?;
    let RecvState::Data(data) = outcome else {
        return block_retry();
    };
    if !data.is_empty() {
        copy_to_user(buf, &data)?;
    }
    net::wake_net();
    yield_now();
    Ok(data.len() as isize)
}

fn read_impl(args: &SyscallArgs) -> Option<SyscallResult> {
    let fd = args.args[0];
    let token = match current_net_token(fd) {
        Ok(Some(token)) => token,
        Ok(None) => return None,
        Err(err) => return Some(Err(err)),
    };
    let proto = match socket_proto(token) {
        Ok(proto) => proto,
        Err(err) => return Some(Err(err)),
    };
    let buf = args.args[1];
    let len = args.args[2];
    Some(match proto {
        Proto::Udp => recv_udp(token, buf, len, 0, 0),
        Proto::Tcp => do_tcp_recv(token, buf, len),
    })
}

fn write_impl(args: &SyscallArgs) -> Option<SyscallResult> {
    let fd = args.args[0];
    let token = match current_net_token(fd) {
        Ok(Some(token)) => token,
        Ok(None) => return None,
        Err(err) => return Some(Err(err)),
    };
    let proto = match socket_proto(token) {
        Ok(proto) => proto,
        Err(err) => return Some(Err(err)),
    };
    let buf = args.args[1];
    let len = args.args[2];
    Some(match proto {
        Proto::Udp => do_udp_send(token, buf, len, None),
        Proto::Tcp => do_tcp_send(token, buf, len),
    })
}

fn sendto_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let buf = args.args[1];
    let len = args.args[2];
    let dest_ptr = args.args[4];
    let addr_len = args.args[5];
    let token = socket_token(fd)?;
    let proto = socket_proto(token)?;
    let dest = if dest_ptr != 0 {
        Some(parse_sockaddr(dest_ptr, addr_len)?)
    } else {
        None
    };
    match proto {
        Proto::Udp => do_udp_send(token, buf, len, dest),
        Proto::Tcp => {
            if dest.is_some() {
                return Err(Errno::EISCONN);
            }
            do_tcp_send(token, buf, len)
        }
    }
}

fn recvfrom_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let buf = args.args[1];
    let len = args.args[2];
    let src_ptr = args.args[4];
    let len_ptr = args.args[5];
    let token = socket_token(fd)?;
    let proto = socket_proto(token)?;
    match proto {
        Proto::Udp => recv_udp(token, buf, len, src_ptr, len_ptr),
        Proto::Tcp => do_tcp_recv(token, buf, len),
    }
}

fn setsockopt_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let level = args.args[1] as i32;
    let option = args.args[2] as i32;
    let value_ptr = args.args[3];
    let len = args.args[4] as usize;
    let token = socket_token(fd)?;
    let mut raw = [0u8; 4];
    if len > 0 {
        let count = core::cmp::min(len, raw.len());
        copy_from_user(value_ptr, &mut raw[..count])?;
    }
    let value = i32::from_le_bytes(raw);
    net::with_net(|state| -> Result<(), Errno> {
        let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
        match (level, option) {
            (1, 2) => socket.opts.reuseaddr = value != 0,
            (1, 7) => socket.opts.sndbuf = value,
            (1, 8) => socket.opts.rcvbuf = value,
            (6, 1) => socket.opts.nodelay = value != 0,
            (41, 26) => socket.opts.v6only = value != 0,
            _ => {}
        }
        Ok(())
    })?;
    Ok(0)
}

fn getsockopt_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let level = args.args[1] as i32;
    let option = args.args[2] as i32;
    let value_ptr = args.args[3];
    let len_ptr = args.args[4];
    let token = socket_token(fd)?;
    if len_ptr == 0 {
        return Err(Errno::EFAULT);
    }
    let user_len = read_u32_user(len_ptr)? as usize;
    let (data, actual) = net::with_net(|state| -> Result<(Vec<u8>, usize), Errno> {
        let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
        match (level, option) {
            (1, 2) => Ok((
                (if socket.opts.reuseaddr { 1i32 } else { 0 })
                    .to_le_bytes()
                    .to_vec(),
                4,
            )),
            (1, 7) => {
                let value = if socket.opts.sndbuf > 0 {
                    socket.opts.sndbuf
                } else {
                    DEFAULT_SOCKBUF
                };
                Ok((value.to_le_bytes().to_vec(), 4))
            }
            (1, 8) => {
                let value = if socket.opts.rcvbuf > 0 {
                    socket.opts.rcvbuf
                } else {
                    DEFAULT_SOCKBUF
                };
                Ok((value.to_le_bytes().to_vec(), 4))
            }
            (6, 1) => Ok((
                (if socket.opts.nodelay { 1i32 } else { 0 })
                    .to_le_bytes()
                    .to_vec(),
                4,
            )),
            (6, 2) => Ok((65495i32.to_le_bytes().to_vec(), 4)),
            (6, 11) => {
                let size = core::cmp::min(core::cmp::max(user_len, 4), 256);
                Ok((vec![0u8; size], size))
            }
            (6, 13) => Ok((b"reno\0".to_vec(), 5)),
            (41, 26) => Ok((
                (if socket.opts.v6only { 1i32 } else { 0 })
                    .to_le_bytes()
                    .to_vec(),
                4,
            )),
            _ => {
                let size = core::cmp::min(user_len, 64);
                Ok((vec![0u8; size], size))
            }
        }
    })?;
    let count = core::cmp::min(user_len, data.len());
    if count > 0 {
        copy_to_user(value_ptr, &data[..count])?;
    }
    write_u32_user(len_ptr, actual as u32)?;
    Ok(0)
}

fn fcntl_impl(args: &SyscallArgs) -> Option<SyscallResult> {
    let fd = args.args[0];
    let cmd = args.args[1];
    let arg = args.args[2];
    let token = match current_net_token(fd) {
        Ok(Some(token)) => token,
        Ok(None) => return None,
        Err(err) => return Some(Err(err)),
    };
    match cmd {
        0 | 1030 => None,
        3 => Some(Ok(net::with_net(|state| {
            state
                .sockets
                .get(&token)
                .map_or(0, |socket| socket.opts.flags as isize)
        }))),
        4 => {
            net::with_net(|state| {
                if let Some(socket) = state.sockets.get_mut(&token) {
                    socket.opts.flags = arg;
                    socket.opts.nonblock = arg & O_NONBLOCK != 0;
                }
            });
            Some(Ok(0))
        }
        _ => Some(Ok(0)),
    }
}

fn close_impl(args: &SyscallArgs) -> Option<SyscallResult> {
    let fd = args.args[0];
    let kind = current_fd_kind(fd)?;
    let token = net_token_of(&kind)?;
    let closed = process::with_current_process(|proc| proc.close_fd(fd)).unwrap_or(false);
    if !closed {
        return Some(Err(Errno::EBADF));
    }
    if !process::has_pipe_writer(token) {
        net::with_net(|state| {
            state.sockets.remove(&token);
        });
    }
    net::wake_net();
    Some(Ok(0))
}

fn timespec_to_ms(addr: usize) -> Result<Option<u64>, Errno> {
    if addr == 0 {
        return Ok(None);
    }
    let mut raw = [0u8; 16];
    copy_from_user(addr, &mut raw)?;
    let sec = i64::from_le_bytes(raw[..8].try_into().unwrap());
    let nsec = i64::from_le_bytes(raw[8..].try_into().unwrap());
    if sec < 0 || nsec < 0 || nsec >= 1_000_000_000 {
        return Err(Errno::EINVAL);
    }
    Ok(Some(
        (sec as u64)
            .saturating_mul(1000)
            .saturating_add((nsec as u64).div_ceil(1_000_000)),
    ))
}

fn read_fdset(ptr: usize, words: usize) -> Result<Vec<u64>, Errno> {
    let mut bits = vec![0u64; words];
    if ptr == 0 || words == 0 {
        return Ok(bits);
    }
    let mut raw = vec![0u8; words * 8];
    copy_from_user(ptr, &mut raw)?;
    for (index, word) in bits.iter_mut().enumerate() {
        *word = u64::from_le_bytes(raw[index * 8..index * 8 + 8].try_into().unwrap());
    }
    Ok(bits)
}

fn write_fdset(ptr: usize, bits: &[u64], words: usize) -> Result<(), Errno> {
    if ptr == 0 || words == 0 {
        return Ok(());
    }
    let mut raw = vec![0u8; words * 8];
    for (index, word) in bits.iter().enumerate().take(words) {
        raw[index * 8..index * 8 + 8].copy_from_slice(&word.to_le_bytes());
    }
    copy_to_user(ptr, &raw)
}

fn pselect6_impl(args: &SyscallArgs) -> SyscallResult {
    let nfds = args.args[0];
    if nfds > 4096 {
        return Err(Errno::EINVAL);
    }
    let read_ptr = args.args[1];
    let write_ptr = args.args[2];
    let except_ptr = args.args[3];
    let timeout = timespec_to_ms(args.args[4])?;
    let words = nfds.div_ceil(64);
    let read_bits = if read_ptr != 0 {
        read_fdset(read_ptr, words)?
    } else {
        vec![0u64; words]
    };
    let write_bits = if write_ptr != 0 {
        read_fdset(write_ptr, words)?
    } else {
        vec![0u64; words]
    };
    let _pid = process::current_pid_value().ok_or(Errno::EINVAL)?;
    let now = ostd::hal::current_time_ms();
    let active = process::poll_wait_active();
    let deadline = if active {
        let stored = process::poll_wait_deadline_ms();
        (stored != 0).then_some(stored)
    } else {
        timeout.map(|ms| now.saturating_add(ms))
    };
    let infos: Vec<FdInfo> = process::with_current_process(|proc| {
        (0..nfds)
            .map(|fd| match proc.get_fd(fd) {
                None => FdInfo::Invalid,
                Some(kind) => {
                    if let Some(token) = net_token_of(kind) {
                        return FdInfo::Net(token);
                    }
                    match kind {
                        FdKind::PipeRead(id) => FdInfo::PipeRead(*id),
                        FdKind::PipeWrite(id) => FdInfo::PipeWrite(*id),
                        FdKind::Socket { read_id, write_id } => FdInfo::SocketPair {
                            read_id: *read_id,
                            write_id: *write_id,
                        },
                        _ => FdInfo::Other,
                    }
                }
            })
            .collect()
    })
    .unwrap_or_else(|| (0..nfds).map(|_| FdInfo::Invalid).collect());
    let pipe_readable = |id: usize| {
        crate::fs::vfs::with_vfs(|vfs| vfs.pipe_poll(id))
            .flatten()
            .is_some_and(|poll| poll.readable)
            || !process::has_pipe_writer(id)
    };
    let pipe_writable = |id: usize| {
        !process::has_pipe_reader(id)
            || crate::fs::vfs::with_vfs(|vfs| vfs.pipe_poll(id))
                .flatten()
                .is_some_and(|poll| poll.writable)
    };
    let (read_out, write_out, ready) = net::with_net(|state| {
        let mut read_out = vec![0u64; words];
        let mut write_out = vec![0u64; words];
        let mut ready = 0usize;
        for fd in 0..nfds {
            let word = fd / 64;
            let bit = 1u64 << (fd % 64);
            let want_read = read_ptr != 0 && read_bits[word] & bit != 0;
            let want_write = write_ptr != 0 && write_bits[word] & bit != 0;
            if !want_read && !want_write {
                continue;
            }
            let (read_ready, write_ready) = match &infos[fd] {
                FdInfo::Invalid => (false, false),
                FdInfo::Other => (want_read, want_write),
                FdInfo::Net(token) => (
                    want_read && socket_readable(state, *token),
                    want_write && socket_writable(state, *token),
                ),
                FdInfo::PipeRead(id) => (want_read && pipe_readable(*id), false),
                FdInfo::PipeWrite(id) => (false, want_write && pipe_writable(*id)),
                FdInfo::SocketPair { read_id, write_id } => (
                    want_read && pipe_readable(*read_id),
                    want_write && pipe_writable(*write_id),
                ),
            };
            if read_ready {
                read_out[word] |= bit;
            }
            if write_ready {
                write_out[word] |= bit;
            }
            if read_ready || write_ready {
                ready += 1;
            }
        }
        (read_out, write_out, ready)
    });
    let expired = deadline.is_some_and(|deadline| now >= deadline);
    if ready > 0 || expired || timeout == Some(0) {
        if active {
            process::clear_poll_wait();
        }
        if read_ptr != 0 {
            write_fdset(read_ptr, &read_out, words)?;
        }
        if write_ptr != 0 {
            write_fdset(write_ptr, &write_out, words)?;
        }
        if except_ptr != 0 {
            write_fdset(except_ptr, &vec![0u64; words], words)?;
        }
        if ready > 0 {
            yield_now();
        }
        return Ok(ready as isize);
    }
    if !active {
        process::begin_poll_wait(deadline.unwrap_or(0));
    }
    block_retry_until(deadline.unwrap_or(0))
}

fn setsid_impl(_args: &SyscallArgs) -> SyscallResult {
    process::current_pid_value()
        .map(|pid| pid as isize)
        .ok_or(Errno::ESRCH)
}

const MSGHDR_SIZE: usize = 56;
const IOV_SIZE: usize = 16;

fn read_iovs(iov_ptr: usize, iov_len: usize) -> Result<Vec<(usize, usize)>, Errno> {
    if iov_len == 0 {
        return Ok(Vec::new());
    }
    if iov_ptr == 0 || iov_len > 1024 {
        return Err(Errno::EINVAL);
    }
    let mut iovs = Vec::with_capacity(iov_len);
    for index in 0..iov_len {
        let slot = iov_ptr
            .checked_add(index.checked_mul(IOV_SIZE).ok_or(Errno::EINVAL)?)
            .ok_or(Errno::EFAULT)?;
        let mut raw = [0u8; IOV_SIZE];
        copy_from_user(slot, &mut raw)?;
        let base = u64::from_le_bytes(raw[..8].try_into().unwrap()) as usize;
        let len = u64::from_le_bytes(raw[8..16].try_into().unwrap()) as usize;
        iovs.push((base, len));
    }
    Ok(iovs)
}

fn read_msghdr(ptr: usize) -> Result<[u8; MSGHDR_SIZE], Errno> {
    if ptr == 0 {
        return Err(Errno::EFAULT);
    }
    let mut raw = [0u8; MSGHDR_SIZE];
    copy_from_user(ptr, &mut raw)?;
    Ok(raw)
}

fn gather_iov_data(iovs: &[(usize, usize)], limit: usize) -> Result<Vec<u8>, Errno> {
    let mut total = 0usize;
    for &(_, len) in iovs {
        total = total.checked_add(len).ok_or(Errno::EMSGSIZE)?;
        if total > limit {
            return Err(Errno::EMSGSIZE);
        }
    }
    let mut data = Vec::with_capacity(total.min(256 * 1024));
    for &(base, len) in iovs {
        if len == 0 {
            continue;
        }
        let mut chunk = vec![0u8; len];
        copy_from_user(base, &mut chunk)?;
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn scatter_iov_data(iovs: &[(usize, usize)], data: &[u8]) -> Result<(), Errno> {
    let mut offset = 0usize;
    for &(base, len) in iovs {
        if offset >= data.len() {
            break;
        }
        let count = core::cmp::min(len, data.len() - offset);
        if count > 0 {
            copy_to_user(base, &data[offset..offset + count])?;
            offset += count;
        }
    }
    Ok(())
}

fn write_msghdr(ptr: usize, name_len: u32, flags: i32) -> Result<(), Errno> {
    copy_to_user(ptr + 8, &name_len.to_le_bytes())?;
    copy_to_user(ptr + 48, &flags.to_le_bytes())
}

fn recv_sockaddr(
    raw: &[u8; MSGHDR_SIZE],
    src: Option<SockAddr>,
    domain: u16,
) -> Result<u32, Errno> {
    let name_ptr = u64::from_le_bytes(raw[..8].try_into().unwrap()) as usize;
    let initial_len = u32::from_le_bytes(raw[8..12].try_into().unwrap());
    let Some(src) = src else {
        return Ok(0);
    };
    if name_ptr == 0 || initial_len == 0 {
        return Ok(0);
    }
    let (sockaddr, actual) = format_sockaddr(src, domain);
    let count = core::cmp::min(initial_len as usize, actual);
    if count > 0 {
        copy_to_user(name_ptr, &sockaddr[..count])?;
    }
    Ok(actual as u32)
}

fn send_data_to_socket(
    token: usize,
    proto: Proto,
    data: Vec<u8>,
    dest: Option<SockAddr>,
) -> SyscallResult {
    match proto {
        Proto::Udp => udp_send_bytes(token, data, dest),
        Proto::Tcp => {
            if dest.is_some() {
                return Err(Errno::EISCONN);
            }
            tcp_send_bytes(token, data)
        }
    }
}

fn sendmsg_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let msg_ptr = args.args[1];
    let token = socket_token(fd)?;
    let proto = socket_proto(token)?;
    let raw = read_msghdr(msg_ptr)?;
    let name_ptr = u64::from_le_bytes(raw[..8].try_into().unwrap()) as usize;
    let name_len = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
    let iov_ptr = u64::from_le_bytes(raw[16..24].try_into().unwrap()) as usize;
    let iov_len = u64::from_le_bytes(raw[24..32].try_into().unwrap()) as usize;
    let limit = if proto == Proto::Udp {
        UDP_MAX_PAYLOAD
    } else {
        256 * 1024
    };
    let iovs = read_iovs(iov_ptr, iov_len)?;
    let data = gather_iov_data(&iovs, limit)?;
    let dest = if name_ptr != 0 && name_len > 0 {
        Some(parse_sockaddr(name_ptr, name_len)?)
    } else {
        None
    };
    send_data_to_socket(token, proto, data, dest)
}

fn recvmsg_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let msg_ptr = args.args[1];
    let token = socket_token(fd)?;
    let proto = socket_proto(token)?;
    let raw = read_msghdr(msg_ptr)?;
    let iov_ptr = u64::from_le_bytes(raw[16..24].try_into().unwrap()) as usize;
    let iov_len = u64::from_le_bytes(raw[24..32].try_into().unwrap()) as usize;
    let iovs = read_iovs(iov_ptr, iov_len)?;
    let mut total = 0usize;
    for &(_, len) in &iovs {
        total = total.checked_add(len).ok_or(Errno::EMSGSIZE)?;
    }
    match proto {
        Proto::Udp => {
            let outcome = udp_recv_state(token, total)?;
            let RecvState::Data((data, src, domain)) = outcome else {
                return block_retry();
            };
            scatter_iov_data(&iovs, &data)?;
            let name_len = recv_sockaddr(&raw, Some(src), domain)?;
            write_msghdr(msg_ptr, name_len, 0)?;
            net::wake_net();
            yield_now();
            Ok(data.len() as isize)
        }
        Proto::Tcp => {
            let outcome = tcp_recv_state(token, total)?;
            let RecvState::Data(data) = outcome else {
                return block_retry();
            };
            scatter_iov_data(&iovs, &data)?;
            let (src, domain) = net::with_net(|state| {
                state
                    .sockets
                    .get(&token)
                    .map(|socket| (socket.remote, socket.domain))
            })
            .unwrap_or((None, AF_INET));
            let name_len = recv_sockaddr(&raw, src, domain)?;
            write_msghdr(msg_ptr, name_len, 0)?;
            net::wake_net();
            yield_now();
            Ok(data.len() as isize)
        }
    }
}

fn shutdown_impl(args: &SyscallArgs) -> SyscallResult {
    let fd = args.args[0];
    let how = args.args[1];
    if how > 2 {
        return Err(Errno::EINVAL);
    }
    let token = socket_token(fd)?;
    net::with_net(|state| -> Result<(), Errno> {
        let socket = state.sockets.get_mut(&token).ok_or(Errno::ENOTSOCK)?;
        let read = how == 0 || how == 2;
        let write = how == 1 || how == 2;
        if read {
            socket.read_closed = true;
            socket.rx.clear();
        }
        if write {
            socket.write_closed = true;
        }
        Ok(())
    })?;
    net::wake_net();
    Ok(0)
}

fn getrusage_impl(args: &SyscallArgs) -> SyscallResult {
    let addr = args.args[1];
    if addr == 0 {
        return Err(Errno::EFAULT);
    }
    let zeros = [0u8; 144];
    copy_to_user(addr, &zeros)?;
    Ok(0)
}
