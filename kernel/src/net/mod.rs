//! Loopback IPv4/IPv6 TCP and UDP stack backed by per-socket queues.

pub mod api;

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;
use ostd::sync::Mutex;

pub const AF_INET: u16 = 2;
pub const AF_INET6: u16 = 10;
pub const WAKE_ID: usize = 0x3000_0000;

const TOKEN_BASE: usize = 0x4000_0000;
const TOKEN_COUNT: usize = 0x0400_0000;

pub const TCP_RX_LIMIT: usize = 256 * 1024;
pub const UDP_RX_LIMIT: usize = 16;
pub const UDP_MAX_PAYLOAD: usize = 65536;
pub const DEFAULT_SOCKBUF: i32 = 212_992;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SockAddr {
    pub family: u16,
    pub port: u16,
    pub addr: [u8; 16],
}

fn v4_from_v6(addr: &[u8; 16]) -> [u8; 4] {
    let mut v4 = [0u8; 4];
    if addr[..10].iter().all(|&byte| byte == 0) && addr[10] == 0xff && addr[11] == 0xff {
        v4.copy_from_slice(&addr[12..16]);
    } else if addr[..12].iter().all(|&byte| byte == 0) && addr[12..16] == [0, 0, 0, 1] {
        v4 = [127, 0, 0, 1];
    }
    v4
}

impl SockAddr {
    pub fn any(family: u16) -> Self {
        Self {
            family,
            port: 0,
            addr: [0; 16],
        }
    }

    pub fn loopback(family: u16, port: u16) -> Self {
        let mut addr = [0u8; 16];
        if family == AF_INET {
            addr[..4].copy_from_slice(&[127, 0, 0, 1]);
        } else {
            addr[10] = 0xff;
            addr[11] = 0xff;
            addr[12..16].copy_from_slice(&[127, 0, 0, 1]);
        }
        Self { family, port, addr }
    }

    pub fn is_any(&self) -> bool {
        self.addr.iter().all(|&byte| byte == 0)
    }

    pub fn converted(self, family: u16) -> Self {
        if self.family == family {
            return self;
        }
        match (self.family, family) {
            (AF_INET, AF_INET6) => {
                let mut addr = [0u8; 16];
                addr[10] = 0xff;
                addr[11] = 0xff;
                addr[12..16].copy_from_slice(&self.addr[..4]);
                Self {
                    family,
                    port: self.port,
                    addr,
                }
            }
            (AF_INET6, AF_INET) => {
                let mut addr = [0u8; 16];
                addr[..4].copy_from_slice(&v4_from_v6(&self.addr));
                Self {
                    family,
                    port: self.port,
                    addr,
                }
            }
            _ => self,
        }
    }
}

pub struct Datagram {
    pub data: Vec<u8>,
    pub src: SockAddr,
}

#[derive(Clone, Copy)]
pub struct SocketOpts {
    pub reuseaddr: bool,
    pub v6only: bool,
    pub nonblock: bool,
    pub flags: usize,
    pub sndbuf: i32,
    pub rcvbuf: i32,
    pub nodelay: bool,
}

impl SocketOpts {
    fn new() -> Self {
        Self {
            reuseaddr: false,
            v6only: false,
            nonblock: false,
            flags: 2 | 0x8000,
            sndbuf: DEFAULT_SOCKBUF,
            rcvbuf: DEFAULT_SOCKBUF,
            nodelay: false,
        }
    }
}

pub struct Socket {
    pub proto: Proto,
    pub domain: u16,
    pub local: SockAddr,
    pub remote: Option<SockAddr>,
    pub bound: bool,
    pub listening: bool,
    pub pending: VecDeque<usize>,
    pub peer: Option<usize>,
    pub connected: bool,
    pub read_closed: bool,
    pub write_closed: bool,
    pub rx: VecDeque<u8>,
    pub dgrams: VecDeque<Datagram>,
    pub opts: SocketOpts,
}

impl Socket {
    pub fn new(proto: Proto, domain: u16) -> Self {
        Self {
            proto,
            domain,
            local: SockAddr::any(domain),
            remote: None,
            bound: false,
            listening: false,
            pending: VecDeque::new(),
            peer: None,
            connected: false,
            read_closed: false,
            write_closed: false,
            rx: VecDeque::new(),
            dgrams: VecDeque::new(),
            opts: SocketOpts::new(),
        }
    }
}

pub struct NetState {
    next_token: usize,
    next_port: u16,
    pub sockets: BTreeMap<usize, Socket>,
    pub select_deadlines: BTreeMap<usize, Option<u64>>,
    pub wait_args: BTreeMap<usize, usize>,
}

impl NetState {
    fn new() -> Self {
        Self {
            next_token: 0,
            next_port: 40000,
            sockets: BTreeMap::new(),
            select_deadlines: BTreeMap::new(),
            wait_args: BTreeMap::new(),
        }
    }

    pub fn alloc_token(&mut self) -> usize {
        let token = TOKEN_BASE + self.next_token;
        self.next_token = (self.next_token + 1) % TOKEN_COUNT;
        token
    }

    pub fn alloc_port(&mut self) -> u16 {
        for _ in 0..20000 {
            let port = self.next_port;
            self.next_port = if self.next_port >= 60000 {
                40000
            } else {
                self.next_port + 1
            };
            let used = self.sockets.iter().any(|(token, socket)| {
                socket.proto == Proto::Udp
                    && socket.bound
                    && socket.local.port == port
                    && crate::task::process::has_pipe_writer(*token)
            });
            if !used {
                return port;
            }
        }
        40000
    }
}

static NET: spin::Lazy<Mutex<NetState>> = spin::Lazy::new(|| Mutex::new(NetState::new()));

pub fn is_token(value: usize) -> bool {
    (TOKEN_BASE..TOKEN_BASE + TOKEN_COUNT).contains(&value)
}

pub fn with_net<R>(f: impl FnOnce(&mut NetState) -> R) -> R {
    let mut guard = NET.lock();
    f(&mut guard)
}

pub fn wake_net() {
    let _ = crate::task::process::futex_wake(ostd::mm::UserAddr::from_usize(WAKE_ID), usize::MAX);
    crate::task::process::wake_poll_waiters();
}

pub fn prune_dead(state: &mut NetState) {
    let pending: Vec<usize> = state
        .sockets
        .values()
        .flat_map(|socket| socket.pending.iter().copied())
        .collect();
    let dead: Vec<usize> = state
        .sockets
        .keys()
        .copied()
        .filter(|token| !pending.contains(token) && !crate::task::process::has_pipe_writer(*token))
        .collect();
    let removed = !dead.is_empty();
    for token in dead {
        state.sockets.remove(&token);
    }
    if removed {
        wake_net();
    }
}
