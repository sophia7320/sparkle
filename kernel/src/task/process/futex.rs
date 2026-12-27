//! Futexes, robust futex lists, blocking sleeps, and poll waits.

use alloc::vec::Vec;

use ostd::mm::UserAddr;

use crate::syscall::{Errno, SyscallResult};

use super::{
    ProcState, SharedSpace, TASK_MANAGER, current_pid_value, find_proc, find_proc_mut,
    with_current_process,
};

const FUTEX_TID_MASK: u32 = 0x3fff_ffff;
const FUTEX_OWNER_DIED: u32 = 0x4000_0000;
const FUTEX_WAITERS: u32 = 0x8000_0000;
const ROBUST_LIST_HEAD_SIZE: usize = 24;
const ROBUST_LIST_LIMIT: usize = 128;

fn handle_robust_futex(space: &SharedSpace, addr: usize, tid: usize, wakes: &mut Vec<usize>) {
    let mut buf = [0u8; 4];
    if !space.read_user(UserAddr::from_usize(addr), &mut buf) {
        return;
    }
    let value = u32::from_le_bytes(buf);
    if value & FUTEX_TID_MASK != tid as u32 || value & FUTEX_OWNER_DIED != 0 {
        return;
    }
    let died = (value & FUTEX_WAITERS) | FUTEX_OWNER_DIED;
    if !space.write_user(UserAddr::from_usize(addr), &died.to_le_bytes()) {
        return;
    }
    if value & FUTEX_WAITERS != 0 {
        wakes.push(addr);
    }
}

pub(super) fn wake_robust_list(
    space: &SharedSpace,
    head: UserAddr,
    tid: usize,
    wakes: &mut Vec<usize>,
) {
    let head_addr = head.as_usize();
    if head_addr == 0 {
        return;
    }
    let mut header = [0u8; ROBUST_LIST_HEAD_SIZE];
    if !space.read_user(head, &mut header) {
        return;
    }
    let mut entry = u64::from_le_bytes(header[0..8].try_into().unwrap()) as usize;
    let futex_offset = i64::from_le_bytes(header[8..16].try_into().unwrap());
    let pending = u64::from_le_bytes(header[16..24].try_into().unwrap()) as usize;
    let mut limit = ROBUST_LIST_LIMIT;
    while entry != head_addr && limit > 0 {
        limit -= 1;
        let mut next_buf = [0u8; 8];
        if !space.read_user(UserAddr::from_usize(entry), &mut next_buf) {
            break;
        }
        let next = u64::from_le_bytes(next_buf) as usize;
        let futex = (entry as i64).wrapping_add(futex_offset) as usize;
        handle_robust_futex(space, futex, tid, wakes);
        if next == entry {
            break;
        }
        entry = next;
    }
    if pending != 0 {
        let futex = (pending as i64).wrapping_add(futex_offset) as usize;
        handle_robust_futex(space, futex, tid, wakes);
    }
}

pub fn set_robust_list(head: UserAddr, len: usize) -> SyscallResult {
    if len != ROBUST_LIST_HEAD_SIZE {
        return Err(Errno::EINVAL);
    }
    with_current_process(|proc| proc.robust_list = head).ok_or(Errno::EINVAL)?;
    Ok(0)
}

/// Returns the current task's robust-list head address and ABI size.
pub fn get_robust_list(pid: i32, head_ptr: UserAddr, len_ptr: UserAddr) -> SyscallResult {
    let (head, space) = {
        let guard = TASK_MANAGER.lock();
        let state = guard.as_ref().ok_or(Errno::ESRCH)?;
        let current = state.current;
        if pid != 0 && pid as usize != current {
            return Err(Errno::ESRCH);
        }
        let proc = find_proc(state, current).ok_or(Errno::ESRCH)?;
        let space = proc
            .space
            .as_ref()
            .map(SharedSpace::share)
            .ok_or(Errno::EFAULT)?;
        (proc.robust_list, space)
    };
    if head_ptr.as_usize() == 0 || len_ptr.as_usize() == 0 {
        return Err(Errno::EFAULT);
    }
    if !space.write_user(head_ptr, &(head.as_usize() as u64).to_le_bytes()) {
        return Err(Errno::EFAULT);
    }
    if !space.write_user(len_ptr, &(ROBUST_LIST_HEAD_SIZE as u64).to_le_bytes()) {
        return Err(Errno::EFAULT);
    }
    Ok(0)
}

/// Blocks the current process until at least `ms` milliseconds elapse.
pub fn sleep_current(ms: u64) {
    if ms == 0 {
        return;
    }
    let wake_at = ostd::hal::current_time_ms().saturating_add(ms);
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let current = state.current;
    if let Some(proc) = find_proc_mut(state, current) {
        proc.state = ProcState::Sleeping;
        proc.sleep_until_ms = wake_at;
        if let Some(ctx) = proc.ctx.as_deref_mut() {
            ctx.set_syscall_return(0);
        }
    }
}

pub fn futex_wait(addr: UserAddr, expected: u32, timeout_ms: Option<u64>) -> SyscallResult {
    let value = with_current_process(|proc| {
        let space = proc.space.as_ref()?;
        let mut buf = [0u8; 4];
        if !space.read_user(addr, &mut buf) {
            return None;
        }
        Some(u32::from_le_bytes(buf))
    })
    .flatten()
    .ok_or(Errno::EFAULT)?;
    if value != expected {
        return Err(Errno::EAGAIN);
    }
    if timeout_ms == Some(0) {
        return Err(Errno::ETIMEDOUT);
    }
    let deadline = timeout_ms
        .map(|ms| ostd::hal::current_time_ms().saturating_add(ms))
        .unwrap_or(0);
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Err(Errno::EINVAL);
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return Err(Errno::EINVAL);
    };
    proc.state = ProcState::WaitingFutex;
    proc.futex_addr = addr.as_usize();
    proc.futex_deadline_ms = deadline;
    if let Some(ctx) = proc.ctx.as_deref_mut() {
        ctx.set_syscall_return(0);
    }
    Ok(0)
}

pub(super) fn futex_wake_addr(addr: usize, count: usize) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Ok(0);
    };
    let pids: Vec<usize> = state
        .procs
        .iter()
        .filter(|(_, proc)| proc.state == ProcState::WaitingFutex && proc.futex_addr == addr)
        .map(|(&pid, _)| pid)
        .take(count)
        .collect();
    let woken = pids.len();
    for pid in pids {
        if let Some(proc) = find_proc_mut(state, pid) {
            let net_wait = proc.futex_addr == crate::net::WAKE_ID;
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            proc.wake_grace = 4;
            if net_wait {
                super::pipe::note_net_poll_wake();
            } else if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.set_syscall_return(0);
            }
        }
        state.enqueue(pid);
    }
    Ok(woken as isize)
}

pub fn futex_wake(addr: UserAddr, count: usize) -> SyscallResult {
    futex_wake_addr(addr.as_usize(), count)
}

pub fn futex_requeue(
    addr: UserAddr,
    new_addr: UserAddr,
    wake_count: usize,
    requeue_count: usize,
) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Ok(0);
    };
    let old = addr.as_usize();
    let new = new_addr.as_usize();
    let mut pids: Vec<usize> = state
        .procs
        .iter()
        .filter(|(_, proc)| proc.state == ProcState::WaitingFutex && proc.futex_addr == old)
        .map(|(&pid, _)| pid)
        .collect();
    let wake_n = core::cmp::min(wake_count, pids.len());
    for pid in pids.drain(..wake_n) {
        if let Some(proc) = find_proc_mut(state, pid) {
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            proc.wake_grace = 4;
            if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.set_syscall_return(0);
            }
        }
        state.enqueue(pid);
    }
    let mute_n = core::cmp::min(requeue_count, pids.len());
    for pid in pids.into_iter().take(mute_n) {
        if let Some(proc) = find_proc_mut(state, pid) {
            proc.futex_addr = new;
        }
    }
    Ok((wake_n + mute_n) as isize)
}

/// Blocks with a net wake source and rewinds the syscall to retry on wakeup.
pub fn block_retry_until(deadline_ms: u64) -> SyscallResult {
    if current_pid_value().is_none() {
        return Err(Errno::EINVAL);
    }
    with_current_process(|proc| {
        proc.state = ProcState::WaitingFutex;
        proc.futex_addr = crate::net::WAKE_ID;
        proc.futex_deadline_ms = deadline_ms;
        if let Some(ctx) = proc.ctx.as_deref_mut() {
            ctx.rewind_sepc(4);
        }
    });
    super::pipe::note_net_poll_wait();
    Ok(0)
}

/// Returns whether the current process is retrying a blocked poll wait.
pub fn poll_wait_active() -> bool {
    with_current_process(|proc| proc.poll_active).unwrap_or(false)
}

/// Returns the stored poll deadline in milliseconds (`0` means infinite).
pub fn poll_wait_deadline_ms() -> u64 {
    with_current_process(|proc| proc.poll_deadline_ms).unwrap_or(0)
}

/// Records the absolute poll deadline before blocking.
pub fn begin_poll_wait(deadline_ms: u64) {
    with_current_process(|proc| {
        proc.poll_active = true;
        proc.poll_deadline_ms = deadline_ms;
    });
}

/// Clears stored poll-wait state after a poll syscall returns to user mode.
pub fn clear_poll_wait() {
    with_current_process(|proc| {
        proc.poll_active = false;
        proc.poll_deadline_ms = 0;
    });
}

/// Blocks the current process in `ppoll`, rewinding the syscall to re-check readiness.
pub fn block_waiting_poll() -> bool {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return false;
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return false;
    };
    proc.state = ProcState::WaitingPoll;
    if let Some(ctx) = proc.ctx.as_deref_mut() {
        ctx.rewind_sepc(4);
    }
    super::pipe::note_net_poll_wait();
    true
}
