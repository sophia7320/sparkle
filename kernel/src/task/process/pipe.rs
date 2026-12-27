//! Pipe wait queues and wakeup notifications.

use alloc::vec::Vec;

use ostd::mm::UserAddr;

use crate::fs::vfs::with_vfs;
use crate::syscall::Errno;

use super::{ProcState, TASK_MANAGER, find_proc_mut};

pub struct PipeWait {
    pub id: usize,
    pub addr: UserAddr,
    pub len: usize,
    pub write: bool,
}

pub fn has_pipe_writer(id: usize) -> bool {
    let guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    state
        .procs
        .values()
        .any(|proc| proc.state != ProcState::Zombie && proc.fds.has_writer(id))
}

/// Marks the current process waiting for data from a pipe.
pub fn wait_pipe_read(id: usize, addr: UserAddr, len: usize) -> bool {
    if !has_pipe_writer(id) {
        return false;
    }
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return false;
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return false;
    };
    proc.state = ProcState::WaitingPipe;
    proc.pending_pipe = Some(PipeWait {
        id,
        addr,
        len,
        write: false,
    });
    true
}

pub fn has_pipe_reader(id: usize) -> bool {
    let guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    state
        .procs
        .values()
        .any(|proc| proc.state != ProcState::Zombie && proc.fds.has_reader(id))
}

pub fn wait_pipe_write(id: usize) -> bool {
    if !has_pipe_reader(id) {
        return false;
    }
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return false;
    };
    let current = state.current;
    let Some(proc) = find_proc_mut(state, current) else {
        return false;
    };
    proc.state = ProcState::WaitingPipe;
    proc.pending_pipe = Some(PipeWait {
        id,
        addr: UserAddr::default(),
        len: 0,
        write: true,
    });
    if let Some(ctx) = proc.ctx.as_deref_mut() {
        ctx.rewind_sepc(4);
    }
    true
}

/// Wakes waiters registered on the loopback network event channel and poll waiters.
pub fn wake_net_waiters() {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let mut pids: Vec<usize> = Vec::new();
    for (&pid, proc) in state.procs.iter_mut() {
        if proc.state == ProcState::WaitingFutex && proc.futex_addr == crate::net::WAKE_ID {
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            proc.wake_grace = 4;
            pids.push(pid);
        }
    }
    for (&pid, proc) in state.procs.iter_mut() {
        if proc.state == ProcState::WaitingPoll {
            proc.state = ProcState::Runnable;
            pids.push(pid);
        }
    }
    for pid in pids {
        state.enqueue(pid);
    }
}

fn notify_pipe_event() {
    crate::net::wake_net();
}

pub fn wake_pipe_writers(id: usize) {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let mut pids: Vec<usize> = Vec::new();
    if let Some(pid) = state.procs.iter().find_map(|(&pid, proc)| {
        if proc.state != ProcState::WaitingPipe {
            return None;
        }
        let wait = proc.pending_pipe.as_ref()?;
        (wait.write && wait.id == id).then_some(pid)
    }) {
        if let Some(proc) = find_proc_mut(state, pid) {
            proc.state = ProcState::Runnable;
            proc.pending_pipe = None;
        }
        pids.push(pid);
    }
    for (&pid, proc) in state.procs.iter_mut() {
        if proc.state == ProcState::WaitingFutex && proc.futex_addr == crate::net::WAKE_ID {
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            proc.wake_grace = 4;
            pids.push(pid);
        }
    }
    for (&pid, proc) in state.procs.iter_mut() {
        if proc.state == ProcState::WaitingPoll {
            proc.state = ProcState::Runnable;
            pids.push(pid);
        }
    }
    for pid in pids {
        state.enqueue(pid);
    }
}

fn wake_pipe_writers_inner(id: usize) {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let Some(pid) = state.procs.iter().find_map(|(&pid, proc)| {
        if proc.state != ProcState::WaitingPipe {
            return None;
        }
        let wait = proc.pending_pipe.as_ref()?;
        (wait.write && wait.id == id).then_some(pid)
    }) else {
        return;
    };
    if let Some(proc) = find_proc_mut(state, pid) {
        proc.state = ProcState::Runnable;
        proc.pending_pipe = None;
    }
    state.enqueue(pid);
}

/// Wakes readers waiting on `id` when data or writer EOF arrives.
pub fn wake_pipe_readers(id: usize) {
    wake_pipe_readers_inner(id);
    notify_pipe_event();
}

fn wake_pipe_readers_inner(id: usize) {
    loop {
        let waiter = {
            let guard = TASK_MANAGER.lock();
            let Some(state) = guard.as_ref() else {
                return;
            };
            state.procs.iter().find_map(|(&pid, proc)| {
                if proc.state != ProcState::WaitingPipe {
                    return None;
                }
                let wait = proc.pending_pipe.as_ref()?;
                if wait.write || wait.id != id {
                    return None;
                }
                Some((pid, wait.addr, wait.len))
            })
        };
        let Some((pid, addr, len)) = waiter else {
            return;
        };

        let count = core::cmp::min(len, 4096);
        if count <= 256 {
            let mut stack = [0u8; 256];
            let Some(read) = with_vfs(|vfs| vfs.pipe_read(id, &mut stack[..count])).flatten()
            else {
                return;
            };
            let data = &stack[..read];
            let eof = data.is_empty() && !has_pipe_writer(id);
            if data.is_empty() && !eof {
                return;
            }
            finish_pipe_reader(id, pid, addr, data, eof);
        } else {
            let mut buf = alloc::vec![0u8; count];
            let Some(read) = with_vfs(|vfs| vfs.pipe_read(id, &mut buf)).flatten() else {
                return;
            };
            buf.truncate(read);
            let eof = buf.is_empty() && !has_pipe_writer(id);
            if buf.is_empty() && !eof {
                return;
            }
            finish_pipe_reader(id, pid, addr, &buf, eof);
        }
    }
}

fn finish_pipe_reader(id: usize, pid: usize, addr: UserAddr, data: &[u8], eof: bool) {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let Some(proc) = find_proc_mut(state, pid) else {
        return;
    };
    if !eof {
        let written = proc
            .space
            .as_ref()
            .is_some_and(|space| space.write_user(addr, data));
        if let Some(ctx) = proc.ctx.as_deref_mut() {
            ctx.set_syscall_return(if written {
                data.len() as isize
            } else {
                Errno::EFAULT.as_isize()
            });
        }
    } else if let Some(ctx) = proc.ctx.as_deref_mut() {
        ctx.set_syscall_return(0);
    }
    proc.state = ProcState::Runnable;
    proc.pending_pipe = None;
    state.enqueue(pid);
    drop(guard);
    if !data.is_empty() {
        wake_pipe_writers_inner(id);
    }
}
