//! Signal dispositions, delivery, masked waits, and limits.

use alloc::vec::Vec;

use ostd::hal::{
    RT_SIGFRAME_SIZE, RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_VA, SignalInfo, TrapFrame,
    decode_rt_sigframe, encode_rt_sigframe,
};
use ostd::mm::UserAddr;

use crate::fs::fd::CloseEvents;
use crate::syscall::{Errno, SyscallResult};

use super::lifecycle::{exit_current, shares_fd_table};
use super::{ProcState, Process, SharedSpace, TASK_MANAGER, TaskManager, find_proc, find_proc_mut};

pub(super) const RLIMIT_COUNT: usize = 16;
const RLIMIT_STACK: usize = 3;
pub const RLIMIT_NOFILE: usize = 7;
const RLIM_INFINITY: u64 = u64::MAX;
const DEFAULT_STACK_RLIMIT: u64 = 8 * 1024 * 1024;
const DEFAULT_NOFILE_RLIMIT: u64 = 1024;

pub(super) fn default_rlimits() -> [(u64, u64); RLIMIT_COUNT] {
    let mut limits = [(RLIM_INFINITY, RLIM_INFINITY); RLIMIT_COUNT];
    limits[RLIMIT_STACK] = (DEFAULT_STACK_RLIMIT, RLIM_INFINITY);
    limits[RLIMIT_NOFILE] = (DEFAULT_NOFILE_RLIMIT, DEFAULT_NOFILE_RLIMIT);
    limits
}

/// Userspace signal disposition stored per signal number.
#[derive(Clone, Copy, Default)]
pub struct SigAction {
    pub handler: usize,
    pub flags: usize,
    pub restorer: usize,
    pub mask: u64,
}

/// Default signal disposition (`SIG_DFL`) consumed by [`set_sigaction`].
pub const SIG_DFL: usize = 0;
/// Ignore signal disposition (`SIG_IGN`) consumed by [`set_sigaction`].
pub const SIG_IGN: usize = 1;
/// Run the handler on the alternate signal stack.
pub const SA_ONSTACK: usize = 0x0800_0000;
/// Do not add the delivered signal to the handler's blocked mask.
pub const SA_NODEFER: usize = 0x4000_0000;

pub(super) const SIGKILL: i32 = 9;
pub(super) const SIGSEGV: i32 = 11;
const SIGCHLD: i32 = 17;
pub(super) const SIGALRM: i32 = 14;
const SIGSTOP: i32 = 19;

pub(super) fn sig_bit(signo: i32) -> u64 {
    if (1..=64).contains(&signo) {
        1u64 << (signo - 1)
    } else {
        0
    }
}

fn default_ignored(signo: i32) -> bool {
    matches!(signo, 17 | 18 | 23 | 28)
}

pub(super) fn interrupt_blocked_proc(proc: &mut Process) -> bool {
    match proc.state {
        ProcState::Sleeping => {
            proc.sleep_until_ms = 0;
            if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.set_syscall_return(Errno::EINTR.as_isize());
            }
            proc.state = ProcState::Runnable;
            true
        }
        ProcState::WaitingFutex => {
            if proc.sigsuspend_active {
                if let Some(ctx) = proc.ctx.as_deref_mut() {
                    ctx.set_syscall_return(Errno::EINTR.as_isize());
                }
            } else if proc.futex_addr == crate::net::WAKE_ID {
                if let Some(ctx) = proc.ctx.as_deref_mut() {
                    ctx.advance_sepc(4);
                    ctx.set_syscall_return(Errno::EINTR.as_isize());
                }
                proc.poll_active = false;
                proc.poll_deadline_ms = 0;
            } else if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.set_syscall_return(Errno::EINTR.as_isize());
            }
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            proc.state = ProcState::Runnable;
            true
        }
        ProcState::WaitingPipe => {
            let rewound = proc.pending_pipe.as_ref().is_some_and(|wait| wait.write);
            if let Some(ctx) = proc.ctx.as_deref_mut() {
                if rewound {
                    ctx.advance_sepc(4);
                }
                ctx.set_syscall_return(Errno::EINTR.as_isize());
            }
            proc.pending_pipe = None;
            proc.state = ProcState::Runnable;
            true
        }
        ProcState::WaitingPoll => {
            if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.advance_sepc(4);
                ctx.set_syscall_return(Errno::EINTR.as_isize());
            }
            proc.poll_active = false;
            proc.poll_deadline_ms = 0;
            proc.state = ProcState::Runnable;
            true
        }
        ProcState::WaitingSignal => {
            if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.set_syscall_return(Errno::EINTR.as_isize());
            }
            proc.sigwait_set = 0;
            proc.sigwait_info = UserAddr::default();
            proc.sigwait_deadline_ms = 0;
            proc.state = ProcState::Runnable;
            true
        }
        ProcState::WaitingChild => {
            if let Some(ctx) = proc.ctx.as_deref_mut() {
                ctx.set_syscall_return(Errno::EINTR.as_isize());
            }
            proc.wait_pid = 0;
            proc.wait_addr = UserAddr::default();
            proc.state = ProcState::Runnable;
            true
        }
        _ => false,
    }
}

pub(super) fn deliver_pending_locked(
    state: &mut TaskManager,
    pid: usize,
    frame: &mut TrapFrame,
    closed: &mut CloseEvents,
) -> bool {
    if RT_SIGFRAME_SIZE == 0 {
        return find_proc(state, pid).is_some_and(|proc| proc.state != ProcState::Zombie);
    }
    loop {
        let (signo, action, mask, altstack, space, code, sender_pid) = {
            let Some(proc) = find_proc_mut(state, pid) else {
                return false;
            };
            if proc.state == ProcState::Zombie {
                return false;
            }
            let deliverable =
                (proc.sig_pending & !proc.sig_mask) | (proc.sig_pending & sig_bit(SIGKILL));
            if deliverable == 0 {
                return true;
            }
            let signo = (deliverable.trailing_zeros() + 1) as i32;
            let mask = if proc.sigsuspend_active {
                let old = proc.sigsuspend_saved;
                proc.sigsuspend_active = false;
                proc.sig_mask = old;
                old
            } else {
                proc.sig_mask
            };
            let action = proc.sig_actions[signo as usize];
            if signo == SIGKILL || (action.handler == SIG_DFL && !default_ignored(signo)) {
                let events = force_kill_locked(state, pid, signo);
                closed.append(events);
                return false;
            }
            let fatal = matches!(signo, 4 | 7 | 8 | 11);
            if !fatal
                && (action.handler == SIG_IGN
                    || (action.handler == SIG_DFL && default_ignored(signo)))
            {
                proc.sig_pending &= !sig_bit(signo);
                continue;
            }
            let Some(space) = proc.space.as_ref().map(SharedSpace::share) else {
                let events = force_kill_locked(state, pid, SIGSEGV);
                closed.append(events);
                return false;
            };
            (
                signo,
                action,
                mask,
                proc.altstack,
                space,
                proc.sig_codes[signo as usize],
                proc.sig_pids[signo as usize] as u32,
            )
        };
        let use_alt = action.flags & SA_ONSTACK != 0 && altstack.flags == 0 && altstack.size != 0;
        let base_sp = if use_alt {
            altstack.sp.saturating_add(altstack.size)
        } else {
            frame.sp().as_usize()
        };
        let Some(frame_addr) = base_sp
            .checked_sub(RT_SIGFRAME_SIZE)
            .map(|addr| addr & !0xf)
        else {
            let events = force_kill_locked(state, pid, SIGSEGV);
            closed.append(events);
            return false;
        };
        let Some(uc_addr) = frame_addr.checked_add(RT_SIGFRAME_UC_OFFSET) else {
            let events = force_kill_locked(state, pid, SIGSEGV);
            closed.append(events);
            return false;
        };
        let info = SignalInfo {
            signo,
            errno: 0,
            code,
            pid: sender_pid,
        };
        let Some(bytes) = encode_rt_sigframe(frame, info, mask, altstack) else {
            if let Some(proc) = find_proc_mut(state, pid) {
                proc.sig_pending &= !sig_bit(signo);
            }
            continue;
        };
        if !space.write_user(ostd::mm::UserAddr::from_usize(frame_addr), &bytes) {
            let events = force_kill_locked(state, pid, SIGSEGV);
            closed.append(events);
            return false;
        }
        let Some(proc) = find_proc_mut(state, pid) else {
            return false;
        };
        proc.sig_pending &= !sig_bit(signo);
        if action.flags & SA_NODEFER == 0 {
            proc.sig_mask |= sig_bit(signo);
        }
        proc.sig_mask |= action.mask;
        proc.sig_mask &= !(sig_bit(SIGKILL) | sig_bit(SIGSTOP));
        frame.set_syscall_arg(0, signo as usize);
        frame.set_syscall_arg(1, frame_addr);
        frame.set_syscall_arg(2, uc_addr);
        frame.set_ra(SIGRETURN_TRAMPOLINE_VA);
        frame.set_sepc(UserAddr::from_usize(action.handler));
        frame.set_sp(UserAddr::from_usize(frame_addr));
        frame.set_user_interrupts_enabled(true);
        return true;
    }
}

fn signal_wait_status(sig: i32) -> i32 {
    sig & 0x7f
}

fn write_siginfo(
    space: Option<&SharedSpace>,
    addr: UserAddr,
    signo: i32,
    code: i32,
    pid: usize,
) -> bool {
    if addr.as_usize() == 0 {
        return true;
    }
    let Some(space) = space else {
        return false;
    };
    let mut buf = [0u8; 128];
    buf[0..4].copy_from_slice(&(signo as u32).to_le_bytes());
    buf[8..12].copy_from_slice(&code.to_le_bytes());
    buf[16..20].copy_from_slice(&(pid as u32).to_le_bytes());
    space.write_user(addr, &buf)
}

pub(super) fn complete_sigwait_locked(proc: &mut Process) -> bool {
    if proc.state != ProcState::WaitingSignal {
        return false;
    }
    let matched = proc.sig_pending & proc.sigwait_set;
    if matched == 0 {
        return false;
    }
    let signo = (matched.trailing_zeros() + 1) as i32;
    proc.sig_pending &= !sig_bit(signo);
    let code = proc.sig_codes[signo as usize];
    let pid = proc.sig_pids[signo as usize];
    let result = if write_siginfo(proc.space.as_ref(), proc.sigwait_info, signo, code, pid) {
        signo as isize
    } else {
        Errno::EFAULT.as_isize()
    };
    if let Some(ctx) = proc.ctx.as_deref_mut() {
        ctx.set_syscall_return(result);
    }
    proc.sigwait_set = 0;
    proc.sigwait_info = UserAddr::default();
    proc.sigwait_deadline_ms = 0;
    proc.sigsuspend_active = false;
    proc.state = ProcState::Runnable;
    true
}

pub fn prlimit_current(
    pid: i32,
    resource: usize,
    new: Option<(u64, u64)>,
) -> Result<(u64, u64), Errno> {
    if resource >= RLIMIT_COUNT {
        return Err(Errno::EINVAL);
    }
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    if pid != 0 && pid != current as i32 {
        return Err(Errno::ESRCH);
    }
    let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
    let old = proc.rlimits[resource];
    if let Some((cur, max)) = new {
        if cur > max {
            return Err(Errno::EINVAL);
        }
        proc.rlimits[resource] = (cur, max);
    }
    Ok(old)
}

pub fn kill_pid(pid: i32, sig: i32, code: i32) -> SyscallResult {
    if !(0..=64).contains(&sig) {
        return Err(Errno::EINVAL);
    }
    let mut closed = CloseEvents::default();
    {
        let mut guard = TASK_MANAGER.lock();
        let Some(state) = guard.as_mut() else {
            return Err(Errno::ESRCH);
        };
        let target = match pid {
            0 => state.current,
            value if value > 0 => value as usize,
            value if value == -1 => {
                let current = state.current;
                let mut candidates = Vec::new();
                for (&id, proc) in state.procs.iter() {
                    if id != current && proc.state != ProcState::Zombie {
                        candidates.push(id);
                    }
                }
                for id in candidates {
                    closed.append(kill_pid_locked(state, id, sig, code));
                }
                drop(guard);
                closed.wake();
                return Ok(0);
            }
            _ => return Err(Errno::ESRCH),
        };
        if find_proc(state, target).is_none() {
            return Err(Errno::ESRCH);
        }
        if sig == 0 {
            return Ok(0);
        }
        closed.append(kill_pid_locked(state, target, sig, code));
    }
    closed.wake();
    Ok(0)
}

pub(super) fn notify_parent_sigchld(state: &mut TaskManager, parent_pid: usize) {
    let mut wake = false;
    if let Some(parent) = find_proc_mut(state, parent_pid) {
        let action = parent.sig_actions[SIGCHLD as usize];
        if action.handler != SIG_IGN {
            parent.sig_pending |= sig_bit(SIGCHLD);
            if complete_sigwait_locked(parent) {
                wake = true;
            } else {
                let ignored = action.handler == SIG_DFL && default_ignored(SIGCHLD);
                let blocked = parent.sig_mask & sig_bit(SIGCHLD) != 0;
                if !ignored && !blocked && interrupt_blocked_proc(parent) {
                    wake = true;
                }
            }
        }
    }
    if wake {
        state.enqueue(parent_pid);
    }
}

fn kill_pid_locked(state: &mut TaskManager, pid: usize, sig: i32, code: i32) -> CloseEvents {
    if sig == 0 {
        return CloseEvents::default();
    }
    let sender = find_proc(state, state.current).map_or(0, |proc| proc.tgid);
    let Some(proc) = find_proc_mut(state, pid) else {
        return CloseEvents::default();
    };
    if proc.state == ProcState::Zombie {
        return CloseEvents::default();
    }
    let action = proc.sig_actions[sig as usize];
    let ignore = action.handler == SIG_IGN || (action.handler == SIG_DFL && default_ignored(sig));
    if sig == SIGKILL || (action.handler == SIG_DFL && !default_ignored(sig)) {
        return force_kill_locked(state, pid, sig);
    }
    if ignore {
        if action.handler == SIG_IGN {
            proc.sig_pending &= !sig_bit(sig);
        }
        return CloseEvents::default();
    }
    proc.sig_pending |= sig_bit(sig);
    proc.sig_codes[sig as usize] = code;
    proc.sig_pids[sig as usize] = sender;
    let woke = complete_sigwait_locked(proc);
    let blocked = proc.sig_mask & sig_bit(sig) != 0;
    let interrupted =
        !woke && !blocked && proc.state != ProcState::Runnable && interrupt_blocked_proc(proc);
    if woke || interrupted {
        state.enqueue(pid);
    }
    CloseEvents::default()
}

fn force_kill_locked(state: &mut TaskManager, pid: usize, sig: i32) -> CloseEvents {
    let Some((tgid, state_now)) = find_proc(state, pid).map(|proc| (proc.tgid, proc.state)) else {
        return CloseEvents::default();
    };
    if state_now == ProcState::Zombie {
        return CloseEvents::default();
    }
    let mut peers: Vec<usize> = state
        .procs
        .iter()
        .filter(|(_, proc)| proc.tgid == tgid && proc.state != ProcState::Zombie)
        .map(|(&pid, _)| pid)
        .collect();
    peers.sort_by_key(|&pid| pid == tgid);
    let mut closed = CloseEvents::default();
    for pid in peers {
        closed.append(force_kill_one_locked(state, pid, sig));
    }
    closed
}

fn force_kill_one_locked(state: &mut TaskManager, pid: usize, sig: i32) -> CloseEvents {
    let mut closed = CloseEvents::default();
    let shared = shares_fd_table(state, pid);
    let (is_thread, parent_pid, exit_code, retired) = {
        let Some(proc) = find_proc_mut(state, pid) else {
            return closed;
        };
        if proc.state == ProcState::Zombie {
            return closed;
        }
        let is_thread = proc.tgid != proc.pid;
        proc.state = ProcState::Zombie;
        proc.exit_code = signal_wait_status(sig);
        proc.in_queue = false;
        proc.pending_pipe = None;
        if !shared {
            for object in proc.fds.drain() {
                closed.record(&object);
            }
        }
        (is_thread, proc.ppid, proc.exit_code, proc.space.take())
    };
    if let Some(space) = retired {
        if pid == state.current {
            if let Some(old) = state.deferred_space.replace(space) {
                drop(old);
            }
        } else {
            drop(space);
        }
    }
    if is_thread {
        state.procs.remove(&pid);
        return closed;
    }
    if parent_pid != 0 {
        let status = exit_code.to_le_bytes();
        let mut woke_parent = false;
        if let Some(parent) = find_proc_mut(state, parent_pid) {
            if parent.state == ProcState::WaitingChild
                && (parent.wait_pid <= 0 || parent.wait_pid == pid as i32)
            {
                if let Some(space) = parent.space.as_ref() {
                    if parent.wait_addr.as_usize() != 0 {
                        let _ = space.write_user(parent.wait_addr, &status);
                    }
                }
                if let Some(ctx) = parent.ctx.as_deref_mut() {
                    ctx.set_syscall_return(pid as isize);
                }
                parent.state = ProcState::Runnable;
                parent.wait_pid = 0;
                parent.wait_addr = UserAddr::default();
                woke_parent = true;
            }
        }
        if woke_parent {
            state.procs.remove(&pid);
            state.enqueue(parent_pid);
        }
        notify_parent_sigchld(state, parent_pid);
    }
    closed
}

/// Waits for a pending signal in `set`, optionally bounded by `timeout_ms`.
pub fn sigtimedwait_current(set: u64, info: UserAddr, timeout_ms: Option<u64>) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Err(Errno::EINVAL);
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return Err(Errno::EINVAL);
    };
    let set = set & !(sig_bit(SIGKILL) | sig_bit(SIGSTOP));
    let matched = proc.sig_pending & set;
    if matched != 0 {
        let signo = (matched.trailing_zeros() + 1) as i32;
        proc.sig_pending &= !sig_bit(signo);
        let code = proc.sig_codes[signo as usize];
        let pid = proc.sig_pids[signo as usize];
        if write_siginfo(proc.space.as_ref(), info, signo, code, pid) {
            return Ok(signo as isize);
        }
        return Err(Errno::EFAULT);
    }
    if timeout_ms == Some(0) {
        return Err(Errno::EAGAIN);
    }
    let deadline = timeout_ms
        .map(|ms| ostd::hal::current_time_ms().saturating_add(ms))
        .unwrap_or(0);
    proc.state = ProcState::WaitingSignal;
    proc.sigwait_set = set;
    proc.sigwait_info = info;
    proc.sigwait_deadline_ms = deadline;
    Ok(0)
}

pub fn sigsuspend_current(mask: u64) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Err(Errno::EINVAL);
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return Err(Errno::EINVAL);
    };
    let old = proc.sig_mask;
    let new_mask = mask & !(sig_bit(SIGKILL) | sig_bit(SIGSTOP));
    proc.sig_mask = new_mask;
    proc.sigsuspend_saved = old;
    proc.sigsuspend_active = true;
    let deliverable =
        (proc.sig_pending & !new_mask) != 0 || proc.sig_pending & sig_bit(SIGKILL) != 0;
    if deliverable {
        return Err(Errno::EINTR);
    }
    proc.state = ProcState::WaitingFutex;
    proc.futex_addr = usize::MAX;
    proc.futex_deadline_ms = 0;
    Ok(0)
}

/// Installs a signal disposition and returns the previous one.
pub fn set_sigaction(signo: i32, action: Option<SigAction>) -> Result<SigAction, Errno> {
    if !(1..=64).contains(&signo) {
        return Err(Errno::EINVAL);
    }
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let (tgid, old) = {
        let proc = find_proc(state, current).ok_or(Errno::EINVAL)?;
        (proc.tgid, proc.sig_actions[signo as usize])
    };
    if let Some(act) = action {
        if signo == SIGKILL || signo == SIGSTOP {
            if act.handler != SIG_DFL || act.flags != 0 || act.mask != 0 {
                return Err(Errno::EINVAL);
            }
        }
        let installed = SigAction {
            handler: act.handler,
            flags: act.flags,
            restorer: act.restorer,
            mask: act.mask,
        };
        for proc in state.procs.values_mut() {
            if proc.tgid == tgid {
                proc.sig_actions[signo as usize] = installed;
                if act.handler == SIG_IGN {
                    proc.sig_pending &= !sig_bit(signo);
                }
            }
        }
    }
    Ok(old)
}

/// Applies `how` to the blocked signal mask and returns the previous mask.
pub fn set_sigprocmask(how: usize, set: Option<u64>) -> Result<u64, Errno> {
    if how > 2 {
        return Err(Errno::EINVAL);
    }
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
    let old = proc.sig_mask;
    if let Some(bits) = set {
        let mut mask = match how {
            0 => old | bits,
            1 => old & !bits,
            _ => bits,
        };
        mask &= !(sig_bit(SIGKILL) | sig_bit(SIGSTOP));
        proc.sig_mask = mask;
    }
    Ok(old)
}

/// Restores the saved user context from the `rt_sigframe` on the user stack.
pub fn sigreturn_current() -> SyscallResult {
    if RT_SIGFRAME_SIZE == 0 {
        return Err(Errno::EINVAL);
    }
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Err(Errno::EINVAL);
    };
    let current = state.current;
    let (space, mut frame) = {
        let proc = find_proc(state, current).ok_or(Errno::EINVAL)?;
        let space = proc
            .space
            .as_ref()
            .map(SharedSpace::share)
            .ok_or(Errno::EINVAL)?;
        let frame = *proc.ctx.as_deref().ok_or(Errno::EINVAL)?;
        (space, frame)
    };
    let mut bytes = [0u8; RT_SIGFRAME_SIZE];
    let Some(saved) = space
        .read_user(frame.sp(), &mut bytes)
        .then(|| decode_rt_sigframe(&bytes, &mut frame))
        .flatten()
    else {
        drop(guard);
        let _ = exit_current(139);
        return Ok(0);
    };
    let Some(proc) = find_proc_mut(state, current) else {
        return Err(Errno::EINVAL);
    };
    proc.sig_mask = saved.mask & !(sig_bit(SIGKILL) | sig_bit(SIGSTOP));
    proc.altstack = saved.altstack;
    proc.set_ctx(&frame);
    proc.jump_to_user = true;
    Ok(0)
}
