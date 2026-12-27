use alloc::vec;
use alloc::vec::Vec;

use crate::fs::fd::{self, FileObject};
use crate::net::{self, AF_INET, AF_INET6, DEFAULT_SOCKBUF, Proto, SockAddr, Socket};
use crate::syscall::{Errno, SyscallArgs, SyscallResult};
use crate::task::process;

use super::tcp::{do_tcp_recv, do_tcp_send};
use super::udp::{do_udp_send, recv_udp};
use super::{
    O_NONBLOCK, block_retry, copy_from_user, copy_to_user, parse_sockaddr, put_sockaddr,
    read_u32_user, socket_proto, socket_token, write_u32_user, yield_now,
};

pub(super) fn socket_impl(args: &SyscallArgs) -> SyscallResult {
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
        let allocated = fd::alloc_current(FileObject::Socket(token));
        if allocated.is_err() {
            state.sockets.remove(&token);
        }
        allocated
    })?;
    Ok(fd as isize)
}

pub(super) fn bind_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn listen_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn accept_impl(args: &SyscallArgs) -> SyscallResult {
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
    let new_fd = match fd::alloc_current(FileObject::Socket(server_token)) {
        Ok(fd) => fd,
        Err(err) => {
            net::with_net(|state| {
                state.sockets.remove(&server_token);
            });
            return Err(err);
        }
    };
    if addr_ptr != 0 {
        put_sockaddr(addr_ptr, len_ptr, remote, domain)?;
    }
    net::wake_net();
    yield_now();
    Ok(new_fd as isize)
}

pub(super) fn connect_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn getsockname_impl(args: &SyscallArgs) -> SyscallResult {
    let token = socket_token(args.args[0])?;
    let (addr, domain) = net::with_net(|state| -> Result<(SockAddr, u16), Errno> {
        let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
        Ok((socket.local, socket.domain))
    })?;
    put_sockaddr(args.args[1], args.args[2], addr, domain)?;
    Ok(0)
}

pub(super) fn getpeername_impl(args: &SyscallArgs) -> SyscallResult {
    let token = socket_token(args.args[0])?;
    let (addr, domain) = net::with_net(|state| -> Result<(SockAddr, u16), Errno> {
        let socket = state.sockets.get(&token).ok_or(Errno::ENOTSOCK)?;
        let remote = socket.remote.ok_or(Errno::ENOTCONN)?;
        Ok((remote, socket.domain))
    })?;
    put_sockaddr(args.args[1], args.args[2], addr, domain)?;
    Ok(0)
}

pub(super) fn sendto_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn recvfrom_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn setsockopt_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn getsockopt_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(crate) fn socket_fcntl_flags(token: usize) -> isize {
    net::with_net(|state| {
        state
            .sockets
            .get(&token)
            .map_or(0, |socket| socket.opts.flags as isize)
    })
}

pub(crate) fn socket_set_flags(token: usize, arg: usize) {
    net::with_net(|state| {
        if let Some(socket) = state.sockets.get_mut(&token) {
            socket.opts.flags = arg;
            socket.opts.nonblock = arg & O_NONBLOCK != 0;
        }
    });
}

pub(crate) fn socket_read(token: usize, buf: usize, len: usize) -> SyscallResult {
    let proto = socket_proto(token)?;
    match proto {
        Proto::Udp => recv_udp(token, buf, len, 0, 0),
        Proto::Tcp => do_tcp_recv(token, buf, len),
    }
}

pub(crate) fn socket_write(token: usize, buf: usize, len: usize) -> SyscallResult {
    let proto = socket_proto(token)?;
    match proto {
        Proto::Udp => do_udp_send(token, buf, len, None),
        Proto::Tcp => do_tcp_send(token, buf, len),
    }
}

pub(super) fn shutdown_impl(args: &SyscallArgs) -> SyscallResult {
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
