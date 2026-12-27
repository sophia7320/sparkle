//! Minimal cooperative process model for user programs.

mod futex;
mod lifecycle;
mod mmap;
mod pipe;
mod sched;
mod shared_space;
mod shm;
mod signal;
mod timer;
mod vma;

pub use futex::{
    begin_poll_wait, block_retry_until, block_waiting_poll, clear_poll_wait, futex_requeue,
    futex_wait, futex_wake, get_robust_list, poll_wait_active, poll_wait_deadline_ms,
    set_robust_list, sleep_current,
};
pub use lifecycle::{CLONE_REPLACE, clone_current, exit_current, start_init, wait4_current};
pub use mmap::{brk_current, mmap_current, mprotect_current, munmap_current};
pub use pipe::{
    PipeWait, has_pipe_reader, has_pipe_writer, wait_pipe_read, wait_pipe_write, wake_net_waiters,
    wake_pipe_readers, wake_pipe_writers,
};
#[allow(unused_imports)]
pub use sched::{
    SchedEntry, finish_syscall, handle_lazy_page_fault, handle_page_fault, handle_timer_interrupt,
    handle_user_fault, prepare_syscall, rearm_timer, request_resched, suppress_resched,
    yield_current,
};
pub use shared_space::SharedSpace;
pub use shm::{shmat, shmctl, shmdt, shmget};
#[allow(unused_imports)]
pub use signal::{
    RLIMIT_NOFILE, SA_NODEFER, SA_ONSTACK, SIG_DFL, SIG_IGN, SigAction, kill_pid, prlimit_current,
    set_sigaction, set_sigprocmask, sigreturn_current, sigsuspend_current, sigtimedwait_current,
};
pub use timer::{get_real_timer, set_real_timer};

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, BinaryHeap};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use ostd::hal::{SignalAltStack, TrapFrame};
use ostd::mm::UserAddr;
use ostd::sync::Mutex;

use crate::fs::fd::FdTable;
use crate::syscall::{Errno, SyscallResult};

use self::signal::{RLIMIT_COUNT, default_rlimits};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Runnable,
    WaitingChild,
    WaitingPipe,
    Sleeping,
    WaitingFutex,
    WaitingPoll,
    WaitingSignal,
    Zombie,
}

pub struct Process {
    pub pid: usize,
    pub tgid: usize,
    pub ppid: usize,
    pub state: ProcState,
    pub exit_code: i32,
    pub space: Option<SharedSpace>,
    pub ctx: Option<Box<TrapFrame>>,
    pub cwd: String,
    pub comm: String,
    pub exe_path: String,
    pub fds: FdTable,
    pub wait_pid: i32,
    pub wait_addr: UserAddr,
    pub pending_pipe: Option<PipeWait>,
    pub sleep_until_ms: u64,
    pub futex_addr: usize,
    pub futex_deadline_ms: u64,
    pub poll_active: bool,
    pub poll_deadline_ms: u64,
    pub sigwait_set: u64,
    pub sigwait_info: UserAddr,
    pub sigwait_deadline_ms: u64,
    pub sigsuspend_saved: u64,
    pub sigsuspend_active: bool,
    pub sig_actions: [SigAction; 65],
    pub sig_mask: u64,
    pub sig_pending: u64,
    sig_codes: [i32; 65],
    sig_pids: [usize; 65],
    pub altstack: SignalAltStack,
    pub alarm_next_us: u64,
    pub alarm_interval_us: u64,
    pub clear_child_tid: UserAddr,
    pub resched: bool,
    pub suppress_resched: bool,
    /// Remaining syscalls allowed to run without auto-fairness reschedule after a futex wake.
    pub wake_grace: u32,
    pub jump_to_user: bool,
    pub priority: i32,
    pub in_queue: bool,
    pub rlimits: [(u64, u64); RLIMIT_COUNT],
    pub robust_list: UserAddr,
}

impl Process {
    fn set_ctx(&mut self, frame: &TrapFrame) {
        if let Some(ctx) = self.ctx.as_mut() {
            **ctx = *frame;
        } else {
            self.ctx = Some(Box::new(*frame));
        }
    }

    fn new(pid: usize, ppid: usize, space: SharedSpace, cwd: &str) -> Self {
        Self {
            pid,
            tgid: pid,
            ppid,
            state: ProcState::Runnable,
            exit_code: 0,
            space: Some(space),
            ctx: None,
            cwd: cwd.to_string(),
            comm: String::from("init"),
            exe_path: String::from("/init"),
            fds: FdTable::stdio(),
            wait_pid: 0,
            wait_addr: UserAddr::default(),
            pending_pipe: None,
            sleep_until_ms: 0,
            futex_addr: 0,
            futex_deadline_ms: 0,
            poll_active: false,
            poll_deadline_ms: 0,
            sigwait_set: 0,
            sigwait_info: UserAddr::default(),
            sigwait_deadline_ms: 0,
            sigsuspend_saved: 0,
            sigsuspend_active: false,
            sig_actions: [SigAction::default(); 65],
            sig_mask: 0,
            sig_pending: 0,
            sig_codes: [0; 65],
            sig_pids: [0; 65],
            altstack: SignalAltStack::default(),
            alarm_next_us: 0,
            alarm_interval_us: 0,
            clear_child_tid: UserAddr::default(),
            resched: false,
            suppress_resched: false,
            wake_grace: 0,
            jump_to_user: false,
            priority: 0,
            in_queue: false,
            rlimits: default_rlimits(),
            robust_list: UserAddr::default(),
        }
    }
}

pub struct TaskManager {
    pub procs: BTreeMap<usize, Box<Process>>,
    pub queue: BinaryHeap<SchedEntry>,
    pub current: usize,
    pub next_pid: usize,
    pub next_seq: u64,
    deferred_space: Option<SharedSpace>,
    pipe_waiters: BTreeMap<(usize, bool), BTreeSet<usize>>,
}

// Keep the map lookup out of line: inlining this lookup miscompiles Option<&Process>
// results on the LoongArch target.
#[inline(never)]
fn find_proc(state: &TaskManager, pid: usize) -> Option<&Process> {
    state.procs.get(&pid).map(|proc| &**proc)
}

#[inline(never)]
fn find_proc_mut(state: &mut TaskManager, pid: usize) -> Option<&mut Process> {
    state.procs.get_mut(&pid).map(|proc| &mut **proc)
}

static TASK_MANAGER: spin::Lazy<Mutex<Option<TaskManager>>> = spin::Lazy::new(|| Mutex::new(None));

impl TaskManager {
    pub(super) fn register_pipe_waiter(&mut self, pid: usize, id: usize, write: bool) {
        self.pipe_waiters
            .entry((id, write))
            .or_default()
            .insert(pid);
    }

    pub(super) fn remove_pipe_waiter(&mut self, pid: usize, id: usize, write: bool) {
        let key = (id, write);
        let empty = {
            let Some(set) = self.pipe_waiters.get_mut(&key) else {
                return;
            };
            set.remove(&pid);
            set.is_empty()
        };
        if empty {
            self.pipe_waiters.remove(&key);
        }
    }

    pub(super) fn first_pipe_waiter(&self, id: usize, write: bool) -> Option<usize> {
        self.pipe_waiters.get(&(id, write))?.iter().next().copied()
    }

    pub(super) fn take_pipe_waiter(&mut self, id: usize, write: bool) -> Option<usize> {
        let pid = self.first_pipe_waiter(id, write)?;
        self.remove_pipe_waiter(pid, id, write);
        Some(pid)
    }

    fn enqueue(&mut self, pid: usize) {
        let Some(proc) = find_proc_mut(self, pid) else {
            return;
        };
        if proc.state != ProcState::Runnable || proc.in_queue {
            return;
        }
        proc.in_queue = true;
        let entry = SchedEntry {
            priority: proc.priority,
            seq: self.next_seq,
            pid,
        };
        self.next_seq = self.next_seq.wrapping_add(1);
        self.queue.push(entry);
    }

    fn has_other_runnable(&self, pid: usize) -> bool {
        self.queue.iter().any(|entry| {
            entry.pid != pid
                && find_proc(self, entry.pid)
                    .is_some_and(|proc| proc.state == ProcState::Runnable && proc.in_queue)
        })
    }

    fn dequeue_runnable(&mut self) -> usize {
        while let Some(entry) = self.queue.pop() {
            let Some(proc) = find_proc_mut(self, entry.pid) else {
                continue;
            };
            proc.in_queue = false;
            if proc.state == ProcState::Runnable {
                return entry.pid;
            }
        }
        usize::MAX
    }
}

pub fn with_current_process<R>(f: impl FnOnce(&mut Process) -> R) -> Option<R> {
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut()?;
    let pid = state.current;
    let proc = find_proc_mut(state, pid)?;
    Some(f(proc))
}

pub fn current_pid() -> SyscallResult {
    with_current_process(|proc| proc.tgid as isize).ok_or(Errno::EINVAL)
}

pub fn current_tid() -> SyscallResult {
    with_current_process(|proc| proc.pid as isize).ok_or(Errno::EINVAL)
}

pub fn set_tid_address(addr: UserAddr) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Err(Errno::EINVAL);
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return Err(Errno::EINVAL);
    };
    proc.clear_child_tid = addr;
    Ok(proc.pid as isize)
}

pub fn current_ppid() -> SyscallResult {
    with_current_process(|proc| proc.ppid as isize).ok_or(Errno::EINVAL)
}

pub struct ProcInfo {
    pub pid: usize,
    pub ppid: usize,
    pub state: char,
    pub comm: String,
}

pub fn current_pid_value() -> Option<usize> {
    let guard = TASK_MANAGER.lock();
    guard.as_ref().map(|state| state.current)
}

pub fn process_snapshot() -> Vec<ProcInfo> {
    let guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_ref() else {
        return Vec::new();
    };
    state
        .procs
        .values()
        .map(|proc| ProcInfo {
            pid: proc.pid,
            ppid: proc.ppid,
            state: match proc.state {
                ProcState::Runnable => 'R',
                ProcState::WaitingChild
                | ProcState::WaitingPipe
                | ProcState::Sleeping
                | ProcState::WaitingFutex
                | ProcState::WaitingPoll
                | ProcState::WaitingSignal => 'S',
                ProcState::Zombie => 'Z',
            },
            comm: proc.comm.clone(),
        })
        .collect()
}

pub fn process_exists(pid: usize) -> bool {
    let guard = TASK_MANAGER.lock();
    guard
        .as_ref()
        .is_some_and(|state| find_proc(state, pid).is_some())
}
