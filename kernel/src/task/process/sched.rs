//! Scheduler, trap entry points, timer handling, and syscall completion.

use alloc::vec::Vec;
use core::cmp::Ordering;
use core::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use ostd::hal::{RT_SIGFRAME_SIZE, TrapFrame};
use ostd::mm::UserAddr;

use crate::fs::fd::CloseEvents;
use crate::syscall::{Errno, SyscallResult};

use super::signal::{
    SIGALRM, SIGKILL, SIGSEGV, complete_sigwait_locked, deliver_pending_locked,
    interrupt_blocked_proc, sig_bit,
};
use super::{
    ProcState, SharedSpace, TASK_MANAGER, TaskManager, find_proc, find_proc_mut,
    with_current_process,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SchedEntry {
    pub(super) priority: i32,
    pub(super) seq: u64,
    pub(super) pid: usize,
}

impl Ord for SchedEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority
            .cmp(&other.priority)
            .then_with(|| other.seq.cmp(&self.seq))
            .then_with(|| other.pid.cmp(&self.pid))
    }
}

impl PartialOrd for SchedEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Absolute microsecond deadline of the next armed HAL timer, or `0` when disarmed.
static TIMER_ARMED_DEADLINE: AtomicU64 = AtomicU64::new(0);
const SCHED_TIMESLICE_US: u64 = 5_000;

fn earliest_deadline_us(state: &TaskManager) -> Option<u64> {
    state
        .procs
        .values()
        .filter(|proc| proc.state != ProcState::Zombie)
        .filter_map(|proc| {
            let alarm = (proc.alarm_next_us != 0).then_some(proc.alarm_next_us);
            let sleep = (proc.state == ProcState::Sleeping && proc.sleep_until_ms != 0)
                .then(|| proc.sleep_until_ms.saturating_mul(1000));
            let futex = (proc.state == ProcState::WaitingFutex && proc.futex_deadline_ms != 0)
                .then(|| proc.futex_deadline_ms.saturating_mul(1000));
            let poll = (proc.state == ProcState::WaitingPoll && proc.poll_deadline_ms != 0)
                .then(|| proc.poll_deadline_ms.saturating_mul(1000));
            let sigwait = (proc.state == ProcState::WaitingSignal && proc.sigwait_deadline_ms != 0)
                .then(|| proc.sigwait_deadline_ms.saturating_mul(1000));
            [alarm, sleep, futex, poll, sigwait]
                .into_iter()
                .flatten()
                .min()
        })
        .min()
}

/// Arms or disarms the supervisor timer for the earliest pending deadline.
pub fn rearm_timer() {
    let (deadline, deliverable) = {
        let guard = TASK_MANAGER.lock();
        let Some(state) = guard.as_ref() else {
            if TIMER_ARMED_DEADLINE.swap(0, AtomicOrdering::Relaxed) != 0 {
                ostd::hal::acknowledge_timer_interrupt();
            }
            return;
        };
        let deadline = earliest_deadline_us(state);
        let deliverable = find_proc(state, state.current).is_some_and(|proc| {
            proc.state == ProcState::Runnable
                && ((proc.sig_pending & !proc.sig_mask) != 0
                    || proc.sig_pending & sig_bit(SIGKILL) != 0)
        });
        (deadline, deliverable)
    };
    if deadline.is_none() && !deliverable {
        if TIMER_ARMED_DEADLINE.swap(0, AtomicOrdering::Relaxed) != 0 {
            ostd::hal::acknowledge_timer_interrupt();
        }
        return;
    }
    let now = ostd::hal::current_time_us();
    let tick = deliverable.then(|| now.saturating_add(SCHED_TIMESLICE_US));
    let earliest = match (deadline, tick) {
        (Some(deadline), Some(tick)) => Some(deadline.min(tick)),
        (deadline, tick) => deadline.or(tick),
    };
    let prev = TIMER_ARMED_DEADLINE.load(AtomicOrdering::Relaxed);
    match earliest {
        Some(deadline) => {
            if prev == 0 || deadline < prev || prev <= now {
                let delta = deadline.saturating_sub(now).max(1);
                ostd::hal::set_next_timer_after_us(delta);
                TIMER_ARMED_DEADLINE.store(deadline, AtomicOrdering::Relaxed);
            }
        }
        None => {
            if prev != 0 {
                ostd::hal::acknowledge_timer_interrupt();
                TIMER_ARMED_DEADLINE.store(0, AtomicOrdering::Relaxed);
            }
        }
    }
}

struct LazyClock {
    us: Option<u64>,
    ms: Option<u64>,
}

impl LazyClock {
    fn us(&mut self) -> u64 {
        if let Some(value) = self.us {
            value
        } else {
            let value = ostd::hal::current_time_us();
            self.us = Some(value);
            value
        }
    }

    fn ms(&mut self) -> u64 {
        if let Some(value) = self.ms {
            value
        } else {
            let value = self.us() / 1000;
            self.ms = Some(value);
            value
        }
    }
}

fn expire_timers_locked(state: &mut TaskManager) -> bool {
    let mut clock = LazyClock { us: None, ms: None };
    let mut woke = false;
    let mut woke_pids: Vec<usize> = Vec::new();
    for (&pid, proc) in state.procs.iter_mut() {
        if proc.state == ProcState::Zombie {
            continue;
        }
        let was_runnable = proc.state == ProcState::Runnable;
        if proc.alarm_next_us != 0 {
            let now_us = clock.us();
            if proc.alarm_next_us <= now_us {
                proc.sig_pending |= sig_bit(SIGALRM);
                if proc.alarm_interval_us != 0 {
                    let mut next = proc.alarm_next_us.saturating_add(proc.alarm_interval_us);
                    if next <= now_us {
                        next = now_us.saturating_add(proc.alarm_interval_us);
                    }
                    proc.alarm_next_us = next;
                } else {
                    proc.alarm_next_us = 0;
                }
            }
        }
        match proc.state {
            ProcState::Sleeping => {
                let now_ms = clock.ms();
                if proc.sleep_until_ms <= now_ms {
                    proc.sleep_until_ms = 0;
                    proc.state = ProcState::Runnable;
                }
            }
            ProcState::WaitingFutex if proc.futex_deadline_ms != 0 => {
                let now_ms = clock.ms();
                if proc.futex_deadline_ms <= now_ms {
                    if proc.futex_addr != crate::net::WAKE_ID {
                        if let Some(ctx) = proc.ctx.as_deref_mut() {
                            ctx.set_syscall_return(Errno::ETIMEDOUT.as_isize());
                        }
                    }
                    proc.futex_addr = 0;
                    proc.futex_deadline_ms = 0;
                    proc.state = ProcState::Runnable;
                }
            }
            ProcState::WaitingPoll if proc.poll_deadline_ms != 0 => {
                let now_ms = clock.ms();
                if proc.poll_deadline_ms <= now_ms {
                    proc.state = ProcState::Runnable;
                }
            }
            _ => {}
        }
        if proc.state == ProcState::WaitingSignal && !complete_sigwait_locked(proc) {
            if proc.sigwait_deadline_ms != 0 {
                let now_ms = clock.ms();
                if proc.sigwait_deadline_ms <= now_ms {
                    if let Some(ctx) = proc.ctx.as_deref_mut() {
                        ctx.set_syscall_return(Errno::EAGAIN.as_isize());
                    }
                    proc.sigwait_set = 0;
                    proc.sigwait_info = UserAddr::default();
                    proc.sigwait_deadline_ms = 0;
                    proc.state = ProcState::Runnable;
                }
            }
        }
        let pending = proc.sig_pending & !proc.sig_mask;
        let kill = proc.sig_pending & sig_bit(SIGKILL);
        if (pending != 0 || kill != 0) && proc.state != ProcState::Runnable {
            interrupt_blocked_proc(proc);
        }
        if proc.state == ProcState::Runnable && !was_runnable {
            woke = true;
            woke_pids.push(pid);
        }
    }
    for pid in woke_pids {
        state.enqueue(pid);
    }
    woke
}

/// Saves the live trap frame before dispatching a syscall.
pub fn prepare_syscall(frame: &mut TrapFrame) {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let current = state.current;
    if let Some(proc) = find_proc_mut(state, current) {
        if let Some(space) = proc.space.as_ref() {
            space.activate();
        }
        proc.set_ctx(frame);
    }
}

fn resume_process_locked(
    state: &mut TaskManager,
    pid: usize,
    frame: &mut TrapFrame,
    closed: &mut CloseEvents,
    retired_space: &mut Option<SharedSpace>,
) -> bool {
    let Some(proc) = find_proc_mut(state, pid) else {
        log::error!("scheduler: selected process {pid} missing");
        crate::hal::exit(1)
    };
    let Some(ctx) = proc.ctx.as_deref() else {
        log::error!("scheduler: process {pid} missing trap context");
        crate::hal::exit(1)
    };
    *frame = *ctx;
    if let Some(space) = proc.space.as_ref() {
        space.activate();
    }
    *retired_space = state.deferred_space.take();
    let alive = deliver_pending_locked(state, pid, frame, closed);
    if alive {
        if let Some(proc) = find_proc_mut(state, pid) {
            proc.set_ctx(frame);
        }
    }
    alive
}

/// Delivers pending signals and reschedules after a supervisor timer interrupt.
pub fn handle_timer_interrupt(frame: &mut TrapFrame) {
    ostd::hal::acknowledge_timer_interrupt();
    TIMER_ARMED_DEADLINE.store(0, AtomicOrdering::Relaxed);
    loop {
        let mut closed = CloseEvents::default();
        let mut next_pid = None;
        let mut wait_us = None;
        let mut returned = false;
        let mut exit_now = false;
        {
            let mut guard = TASK_MANAGER.lock();
            let Some(state) = guard.as_mut() else {
                drop(guard);
                rearm_timer();
                return;
            };
            expire_timers_locked(state);
            let current = state.current;
            let runnable =
                find_proc(state, current).is_some_and(|proc| proc.state == ProcState::Runnable);
            if runnable {
                if let Some(proc) = find_proc_mut(state, current) {
                    proc.set_ctx(frame);
                }
                if deliver_pending_locked(state, current, frame, &mut closed) {
                    if let Some(proc) = find_proc_mut(state, current) {
                        proc.set_ctx(frame);
                    }
                    state.enqueue(current);
                    let next = state.dequeue_runnable();
                    if next == usize::MAX || next == current {
                        returned = true;
                    } else {
                        state.current = next;
                        next_pid = Some(next);
                    }
                }
            }
            if !returned && next_pid.is_none() {
                if find_proc(state, current).is_some_and(|proc| proc.state == ProcState::Runnable) {
                    state.enqueue(current);
                }
                let pid = state.dequeue_runnable();
                if pid != usize::MAX {
                    state.current = pid;
                    next_pid = Some(pid);
                } else if let Some(deadline_us) = earliest_deadline_us(state) {
                    let now_us = ostd::hal::current_time_us();
                    wait_us = Some(deadline_us.saturating_sub(now_us).max(1));
                } else {
                    exit_now = true;
                }
            }
        }
        closed.wake();
        if returned {
            rearm_timer();
            return;
        }
        if exit_now {
            crate::hal::exit(0);
        }
        if let Some(delay_us) = wait_us {
            let ms = delay_us.div_ceil(1000).max(1);
            ostd::hal::busy_wait_ms(ms);
            continue;
        }
        if let Some(pid) = next_pid {
            let mut closed = CloseEvents::default();
            let mut retired_space = None;
            let alive = {
                let mut guard = TASK_MANAGER.lock();
                let Some(state) = guard.as_mut() else {
                    log::error!("scheduler: task manager missing");
                    crate::hal::exit(1)
                };
                resume_process_locked(state, pid, frame, &mut closed, &mut retired_space)
            };
            drop(retired_space);
            closed.wake();
            if alive {
                rearm_timer();
                return;
            }
            continue;
        }
    }
}

/// Delivers `SIGSEGV` for an unresolved user page fault and reschedules.
pub fn handle_user_fault(frame: &mut TrapFrame) {
    if RT_SIGFRAME_SIZE == 0 {
        log::error!(
            "user page fault: cause={} sepc={:#x} stval={:#x}",
            frame.cause(),
            frame.sepc(),
            frame.stval()
        );
        crate::hal::exit(1);
    }
    let mut closed = CloseEvents::default();
    let mut terminated = false;
    {
        let mut guard = TASK_MANAGER.lock();
        if let Some(state) = guard.as_mut() {
            let current = state.current;
            if let Some(proc) = find_proc_mut(state, current) {
                proc.sig_pending |= sig_bit(SIGSEGV);
                proc.set_ctx(frame);
            }
            if deliver_pending_locked(state, current, frame, &mut closed) {
                if let Some(proc) = find_proc_mut(state, current) {
                    proc.set_ctx(frame);
                }
            } else {
                terminated = true;
            }
        }
    }
    closed.wake();
    if terminated {
        finish_syscall(frame, 0);
    } else {
        rearm_timer();
    }
}

/// Finalizes a syscall and switches to the next runnable process if needed.
pub fn finish_syscall(frame: &mut TrapFrame, result: isize) {
    let mut pending_result = Some(result);
    loop {
        let mut closed = CloseEvents::default();
        let mut next_pid = None;
        let mut wait_us = None;
        let mut returned = false;
        let mut exit_now = false;
        {
            let mut guard = TASK_MANAGER.lock();
            let Some(state) = guard.as_mut() else {
                drop(guard);
                if let Some(r) = pending_result.take() {
                    frame.set_syscall_return(r);
                }
                rearm_timer();
                return;
            };
            let current = state.current;
            let mut need_schedule = false;
            let mut deliver_now = false;
            let mut suppress_next = false;
            if let Some(proc) = find_proc_mut(state, current) {
                if proc.jump_to_user {
                    proc.jump_to_user = false;
                    if let Some(ctx) = proc.ctx.as_deref() {
                        *frame = *ctx;
                    }
                    if let Some(space) = proc.space.as_ref() {
                        space.activate();
                    }
                    pending_result = None;
                    deliver_now = true;
                } else if pending_result.is_some() && proc.state == ProcState::Runnable {
                    if let Some(r) = pending_result.take() {
                        frame.set_syscall_return(r);
                    }
                    proc.set_ctx(frame);
                    if proc.suppress_resched {
                        proc.suppress_resched = false;
                        proc.resched = false;
                        suppress_next = true;
                        deliver_now = true;
                    } else if proc.resched {
                        proc.resched = false;
                        need_schedule = true;
                    } else if proc.wake_grace > 0 {
                        proc.wake_grace -= 1;
                        suppress_next = true;
                        deliver_now = true;
                    } else {
                        deliver_now = true;
                    }
                } else {
                    pending_result = None;
                    need_schedule = true;
                }
            } else {
                pending_result = None;
                need_schedule = true;
            }
            if deliver_now {
                let woke = expire_timers_locked(state);
                if deliver_pending_locked(state, current, frame, &mut closed) {
                    if let Some(proc) = find_proc_mut(state, current) {
                        proc.set_ctx(frame);
                    }
                    if !suppress_next && (woke || state.has_other_runnable(current)) {
                        need_schedule = true;
                    } else {
                        returned = true;
                    }
                } else {
                    need_schedule = true;
                }
            }
            if need_schedule && !returned {
                state.enqueue(current);
                expire_timers_locked(state);
                let pid = state.dequeue_runnable();
                if pid != usize::MAX {
                    state.current = pid;
                    next_pid = Some(pid);
                } else if let Some(deadline_us) = earliest_deadline_us(state) {
                    let now_us = ostd::hal::current_time_us();
                    wait_us = Some(deadline_us.saturating_sub(now_us).max(1));
                } else {
                    exit_now = true;
                }
            }
        }
        closed.wake();
        if returned {
            rearm_timer();
            return;
        }
        if exit_now {
            crate::hal::exit(0);
        }
        if let Some(delay_us) = wait_us {
            let ms = delay_us.div_ceil(1000).max(1);
            ostd::hal::busy_wait_ms(ms);
            continue;
        }
        if let Some(pid) = next_pid {
            let mut closed = CloseEvents::default();
            let mut retired_space = None;
            let alive = {
                let mut guard = TASK_MANAGER.lock();
                let Some(state) = guard.as_mut() else {
                    log::error!("scheduler: task manager missing");
                    crate::hal::exit(1)
                };
                resume_process_locked(state, pid, frame, &mut closed, &mut retired_space)
            };
            drop(retired_space);
            closed.wake();
            if alive {
                rearm_timer();
                return;
            }
            pending_result = None;
            continue;
        }
    }
}

/// Resolves a user write fault for the current process.
pub fn handle_page_fault(va: UserAddr) -> bool {
    let space = with_current_process(|proc| proc.space.as_ref().map(SharedSpace::share)).flatten();
    space.is_some_and(|space| space.handle_fault(va))
}

/// Maps a demand-paged page for a non-write user fault.
pub fn handle_lazy_page_fault(va: UserAddr) -> bool {
    let space = with_current_process(|proc| proc.space.as_ref().map(SharedSpace::share)).flatten();
    space.is_some_and(|space| space.handle_lazy_fault(va))
}

/// Requests a reschedule at the end of the current syscall.
pub fn request_resched() {
    with_current_process(|proc| {
        proc.resched = true;
    });
}

/// Keeps the current console write burst unscheduled until the syscall returns.
pub fn suppress_resched() {
    with_current_process(|proc| {
        proc.suppress_resched = true;
    });
}

pub fn yield_current() -> SyscallResult {
    request_resched();
    Ok(0)
}
