use alloc::vec;
use alloc::vec::Vec;

use crate::net::{self, AF_INET, Proto, SockAddr, UDP_MAX_PAYLOAD};
use crate::syscall::{Errno, SyscallArgs, SyscallResult};

use super::tcp::{tcp_recv_state, tcp_send_bytes};
use super::udp::{udp_recv_state, udp_send_bytes};
use super::{
    RecvState, block_retry, copy_from_user, copy_to_user, format_sockaddr, parse_sockaddr,
    socket_proto, socket_token, yield_now,
};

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

pub(super) fn sendmsg_impl(args: &SyscallArgs) -> SyscallResult {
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

pub(super) fn recvmsg_impl(args: &SyscallArgs) -> SyscallResult {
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
