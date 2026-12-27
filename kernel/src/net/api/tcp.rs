use alloc::vec;
use alloc::vec::Vec;

use crate::net::{self, Proto, TCP_RX_LIMIT};
use crate::syscall::{Errno, SyscallResult};

use super::select::endpoint_alive;
use super::{RecvState, block_retry, copy_from_user, copy_to_user, yield_now};

pub(super) fn tcp_send_bytes(token: usize, data: Vec<u8>) -> SyscallResult {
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

pub(super) fn do_tcp_send(token: usize, buf: usize, len: usize) -> SyscallResult {
    if len == 0 {
        return Ok(0);
    }
    let request = core::cmp::min(len, 256 * 1024);
    let mut data = vec![0u8; request];
    copy_from_user(buf, &mut data)?;
    tcp_send_bytes(token, data)
}

pub(super) fn tcp_recv_state(token: usize, len: usize) -> Result<RecvState<Vec<u8>>, Errno> {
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

pub(super) fn do_tcp_recv(token: usize, buf: usize, len: usize) -> SyscallResult {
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
