use crate::fs::fd::{self, POLLNVAL};
use crate::syscall::{Errno, SyscallArgs, SyscallResult};
use crate::task::process::with_current_process;
use alloc::vec;
use alloc::vec::Vec;
use ostd::mm::UserAddr;

use super::common::{copy_from_user, copy_to_user};

fn timespec_to_ms(addr: usize) -> Result<Option<u64>, Errno> {
    if addr == 0 {
        return Ok(None);
    }
    let mut raw = [0u8; 16];
    copy_from_user(UserAddr::from_usize(addr), &mut raw)?;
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
    copy_from_user(UserAddr::from_usize(ptr), &mut raw)?;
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
    copy_to_user(UserAddr::from_usize(ptr), &raw)
}

pub fn pselect6_impl(args: &SyscallArgs) -> SyscallResult {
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
    let _pid = crate::task::process::current_pid_value().ok_or(Errno::EINVAL)?;
    let now = ostd::hal::current_time_ms();
    let active = crate::task::process::poll_wait_active();
    let deadline = if active {
        let stored = crate::task::process::poll_wait_deadline_ms();
        (stored != 0).then_some(stored)
    } else {
        timeout.map(|ms| now.saturating_add(ms))
    };
    let infos =
        with_current_process(|proc| proc.fds.snapshot(nfds)).unwrap_or_else(|| vec![None; nfds]);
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
            Some(object) => fd::select_ready(object, want_read, want_write),
            None => (false, false),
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
    let expired = deadline.is_some_and(|deadline| now >= deadline);
    if ready > 0 || expired || timeout == Some(0) {
        if active {
            crate::task::process::clear_poll_wait();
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
        return Ok(ready as isize);
    }
    if !active {
        crate::task::process::begin_poll_wait(deadline.unwrap_or(0));
    }
    crate::task::process::block_retry_until(deadline.unwrap_or(0))
}

pub fn ppoll_impl(args: &SyscallArgs) -> SyscallResult {
    let fds_addr = UserAddr::from_usize(args.args[0]);
    let nfds = args.args[1];
    if nfds > 4096 {
        return Err(Errno::EINVAL);
    }
    let timeout_ms = timespec_to_ms(args.args[2])?;
    let active = crate::task::process::poll_wait_active();
    let now_ms = ostd::hal::current_time_ms();
    let deadline_ms = if active {
        crate::task::process::poll_wait_deadline_ms()
    } else {
        match timeout_ms {
            Some(ms) => now_ms.saturating_add(ms),
            None => 0,
        }
    };
    let bytes = nfds.checked_mul(8).ok_or(Errno::EINVAL)?;
    let mut raw_buf = Vec::new();
    raw_buf
        .try_reserve_exact(bytes)
        .map_err(|_| Errno::ENOMEM)?;
    raw_buf.resize(bytes, 0u8);
    if bytes != 0 {
        copy_from_user(fds_addr, &mut raw_buf)?;
    }
    let mut entries: Vec<(i32, u16)> = Vec::new();
    entries.try_reserve_exact(nfds).map_err(|_| Errno::ENOMEM)?;
    for index in 0..nfds {
        let offset = index * 8;
        let fd = i32::from_le_bytes(raw_buf[offset..offset + 4].try_into().unwrap());
        let events = u16::from_le_bytes(raw_buf[offset + 4..offset + 6].try_into().unwrap());
        entries.push((fd, events));
    }
    let max_fd = entries
        .iter()
        .filter(|(fd, _)| *fd >= 0)
        .map(|(fd, _)| (*fd as usize + 1).min(fd::MAX_FDS))
        .max()
        .unwrap_or(0);
    let snapshot = if max_fd == 0 {
        Vec::new()
    } else {
        with_current_process(|proc| proc.fds.snapshot(max_fd)).unwrap_or_default()
    };
    let mut ready = 0isize;
    for (index, (fd, events)) in entries.iter().enumerate() {
        let revents = if *fd < 0 {
            0u16
        } else {
            match snapshot.get(*fd as usize).and_then(Option::as_ref) {
                Some(object) => fd::poll_revents(object, *events),
                None => POLLNVAL,
            }
        };
        let offset = index * 8;
        raw_buf[offset + 6..offset + 8].copy_from_slice(&revents.to_le_bytes());
        if revents != 0 {
            ready += 1;
        }
    }
    let expired = deadline_ms != 0 && now_ms >= deadline_ms;
    if ready > 0 || expired {
        if active {
            crate::task::process::clear_poll_wait();
        }
        if bytes != 0 {
            copy_to_user(fds_addr, &raw_buf)?;
        }
        return Ok(ready);
    }
    if !active {
        crate::task::process::begin_poll_wait(deadline_ms);
    }
    if crate::task::process::block_waiting_poll() {
        Ok(0)
    } else {
        Err(Errno::EINVAL)
    }
}
