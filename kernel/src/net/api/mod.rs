//! Socket, poll, and loopback network system calls.

mod msg;
mod select;
mod socket;
mod tcp;
mod udp;

use crate::fs::fd::{self, FileObject};
use crate::net::{self, AF_INET, AF_INET6, Proto, SockAddr};
use crate::syscall::{Errno, SyscallArgs, SyscallResult};
use crate::task::process;

pub(crate) use self::select::socket_select_ready;
pub(crate) use self::socket::{socket_fcntl_flags, socket_read, socket_set_flags, socket_write};

const O_NONBLOCK: usize = 0x800;

pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult> {
    match num {
        198 | 200 | 201 | 202 | 203 | 204 | 205 | 206 | 207 | 208 | 209 | 210 | 211 | 212 | 242 => {
        }
        _ => return None,
    }
    match num {
        198 => Some(socket::socket_impl(args)),
        200 => Some(socket::bind_impl(args)),
        201 => Some(socket::listen_impl(args)),
        202 | 242 => Some(socket::accept_impl(args)),
        203 => Some(socket::connect_impl(args)),
        204 => Some(socket::getsockname_impl(args)),
        205 => Some(socket::getpeername_impl(args)),
        206 => Some(socket::sendto_impl(args)),
        207 => Some(socket::recvfrom_impl(args)),
        208 => Some(socket::setsockopt_impl(args)),
        209 => Some(socket::getsockopt_impl(args)),
        210 => Some(socket::shutdown_impl(args)),
        211 => Some(msg::sendmsg_impl(args)),
        212 => Some(msg::recvmsg_impl(args)),
        _ => None,
    }
}

pub(super) enum RecvState<T> {
    Data(T),
    Block,
}

pub(super) fn socket_token(fd: usize) -> Result<usize, Errno> {
    current_net_token(fd)?.ok_or(Errno::ENOTSOCK)
}

pub(super) fn socket_proto(token: usize) -> Result<Proto, Errno> {
    net::with_net(|state| {
        state
            .sockets
            .get(&token)
            .map(|socket| socket.proto)
            .ok_or(Errno::ENOTSOCK)
    })
}

pub(super) fn yield_now() {
    process::with_current_process(|proc| {
        proc.resched = true;
    });
}

fn block_retry_until(deadline_ms: u64) -> SyscallResult {
    process::block_retry_until(deadline_ms)
}

pub(super) fn block_retry() -> SyscallResult {
    block_retry_until(0)
}

pub(super) fn copy_from_user(addr: usize, out: &mut [u8]) -> Result<(), Errno> {
    crate::mm::copy_from_user(ostd::mm::UserAddr::from_usize(addr), out)
}

pub(super) fn copy_to_user(addr: usize, data: &[u8]) -> Result<(), Errno> {
    crate::mm::copy_to_user(ostd::mm::UserAddr::from_usize(addr), data)
}

pub(super) fn read_u32_user(addr: usize) -> Result<u32, Errno> {
    let mut raw = [0u8; 4];
    copy_from_user(addr, &mut raw)?;
    Ok(u32::from_le_bytes(raw))
}

pub(super) fn write_u32_user(addr: usize, value: u32) -> Result<(), Errno> {
    copy_to_user(addr, &value.to_le_bytes())
}

pub(super) fn parse_sockaddr(addr: usize, len: usize) -> Result<SockAddr, Errno> {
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

pub(super) fn format_sockaddr(addr: SockAddr, domain: u16) -> ([u8; 28], usize) {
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

pub(super) fn put_sockaddr(
    addr_ptr: usize,
    len_ptr: usize,
    addr: SockAddr,
    domain: u16,
) -> Result<(), Errno> {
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

fn current_net_token(fd: usize) -> Result<Option<usize>, Errno> {
    match fd::current_object(fd)? {
        FileObject::Socket(token) if net::is_token(token) => Ok(Some(token)),
        _ => Ok(None),
    }
}
