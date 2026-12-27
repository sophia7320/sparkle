use alloc::vec::Vec;

use crate::net::{self, AF_INET, NetState, Proto, SockAddr, TCP_RX_LIMIT, UDP_RX_LIMIT};
use crate::task::process;

pub(super) fn socket_readable(state: &NetState, token: usize) -> bool {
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

pub(super) fn endpoint_alive(state: &NetState, token: usize) -> bool {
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

pub(super) fn select_udp_receiver(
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

pub(super) fn socket_writable(state: &NetState, token: usize) -> bool {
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

pub(crate) fn socket_select_ready(token: usize, want_read: bool, want_write: bool) -> (bool, bool) {
    net::with_net(|state| {
        (
            want_read && socket_readable(state, token),
            want_write && socket_writable(state, token),
        )
    })
}
