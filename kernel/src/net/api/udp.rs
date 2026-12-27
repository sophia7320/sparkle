use alloc::vec;
use alloc::vec::Vec;

use crate::net::{self, Datagram, Proto, SockAddr, UDP_MAX_PAYLOAD, UDP_RX_LIMIT};
use crate::syscall::{Errno, SyscallResult};

use super::select::select_udp_receiver;
use super::{RecvState, block_retry, copy_from_user, copy_to_user, put_sockaddr, yield_now};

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

pub(super) fn udp_send_bytes(token: usize, data: Vec<u8>, dest: Option<SockAddr>) -> SyscallResult {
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

pub(super) fn do_udp_send(
    token: usize,
    buf: usize,
    len: usize,
    dest: Option<SockAddr>,
) -> SyscallResult {
    if len > UDP_MAX_PAYLOAD {
        return Err(Errno::EMSGSIZE);
    }
    let mut data = vec![0u8; len];
    if len > 0 {
        copy_from_user(buf, &mut data)?;
    }
    udp_send_bytes(token, data, dest)
}

pub(super) fn udp_recv_state(
    token: usize,
    len: usize,
) -> Result<RecvState<(Vec<u8>, SockAddr, u16)>, Errno> {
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

pub(super) fn recv_udp(
    token: usize,
    buf: usize,
    len: usize,
    src_ptr: usize,
    len_ptr: usize,
) -> SyscallResult {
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
