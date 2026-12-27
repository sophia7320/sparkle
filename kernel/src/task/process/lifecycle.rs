//! Process creation, execution, exit, and wait.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use ostd::hal::SignalAltStack;
use ostd::mm::UserAddr;
use ostd::task::enter_user_root_phys;

use crate::fs::fd::CloseEvents;
use crate::fs::vfs::{normalize, with_vfs};
use crate::syscall::{Errno, SyscallResult};
use crate::task::elf::{LoadedElf, is_elf, load_elf, setup_user_stack};

use super::futex::{futex_wake_addr, wake_robust_list};
use super::signal::{SigAction, notify_parent_sigchld};
use super::{
    ProcState, Process, SharedSpace, TASK_MANAGER, TaskManager, find_proc, find_proc_mut,
    with_current_process,
};

fn load_init() -> Option<(LoadedElf, UserAddr)> {
    let bytes = with_vfs(|vfs| vfs.read_file("/init"))??;
    let mut read_file = |path: &str| with_vfs(|vfs| vfs.read_file(path)).flatten();
    let mut loaded = load_elf(&bytes, &mut read_file)?;
    let sp = setup_user_stack(&mut loaded, &["/init"], &[])?;
    Some((loaded, sp))
}

pub fn start_init() -> ! {
    let Some((loaded, sp)) = load_init() else {
        log::error!("init: failed to load /init");
        crate::hal::exit(1)
    };
    {
        let mut guard = TASK_MANAGER.lock();
        *guard = Some(TaskManager {
            procs: BTreeMap::new(),
            queue: BinaryHeap::new(),
            current: 0,
            next_pid: 2,
            next_seq: 0,
            deferred_space: None,
            pipe_waiters: BTreeMap::new(),
        });
    }
    let entry = loaded.entry;
    let root = {
        let mut guard = TASK_MANAGER.lock();
        let Some(state) = guard.as_mut() else {
            log::error!("init: task manager is not initialized");
            crate::hal::exit(1)
        };
        let pid = 1usize;
        let proc = Box::new(Process::new(
            pid,
            0,
            SharedSpace::new(loaded.space, loaded.brk_start),
            "/",
        ));
        let root = match proc.space.as_ref() {
            Some(space) => {
                space.activate();
                space.root_phys_addr()
            }
            None => {
                log::error!("init: process is missing an address space");
                crate::hal::exit(1)
            }
        };
        state.procs.insert(pid, proc);
        state.current = pid;
        root
    };
    ostd::hal::enable_timer_interrupt();
    enter_user_root_phys(root, entry, sp)
}

const CLONE_FILES: usize = 0x400;
const CLONE_VM: usize = 0x100;
const CLONE_THREAD: usize = 0x1_0000;
const CLONE_SETTLS: usize = 0x8_0000;
const CLONE_PARENT_SETTID: usize = 0x10_0000;
const CLONE_CHILD_CLEARTID: usize = 0x20_0000;
const CLONE_CHILD_SETTID: usize = 0x100_0000;
/// Internal clone flag: replace the current process image instead of creating a child.
pub const CLONE_REPLACE: usize = 1 << 63;

pub fn clone_current(
    flags: usize,
    new_sp: Option<UserAddr>,
    parent_tid: UserAddr,
    child_tid: UserAddr,
    tls: usize,
    path: Option<&str>,
    argv: &[String],
    envp: &[String],
) -> SyscallResult {
    if flags & CLONE_REPLACE != 0 {
        let path = path.ok_or(Errno::EINVAL)?;
        execve_current(path, argv, envp)
    } else {
        clone_process(flags, new_sp, parent_tid, child_tid, tls)
    }
}

fn clone_process(
    flags: usize,
    new_sp: Option<UserAddr>,
    parent_tid: UserAddr,
    child_tid: UserAddr,
    tls: usize,
) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let child_pid = state.next_pid;
    let (
        parent_pid,
        parent_tgid,
        child_space,
        child_ctx,
        cwd,
        comm,
        exe_path,
        fds,
        priority,
        parent_sig_actions,
        parent_sig_mask,
        parent_altstack,
        parent_rlimits,
    ) = {
        let parent = find_proc(state, current).ok_or(Errno::EINVAL)?;
        let parent_ctx = parent.ctx.as_deref().ok_or(Errno::EINVAL)?;
        let parent_space = parent.space.as_ref().ok_or(Errno::EINVAL)?;
        let child_space = if flags & CLONE_VM != 0 {
            parent_space.share()
        } else {
            parent_space.fork().ok_or(Errno::ENOMEM)?
        };
        let mut child_ctx = parent_ctx.fork_child(new_sp);
        if flags & CLONE_SETTLS != 0 {
            child_ctx.set_tls(tls);
        }
        if flags & CLONE_PARENT_SETTID != 0 && parent_tid.as_usize() != 0 {
            let _ = parent_space.write_user(parent_tid, &(child_pid as i32).to_le_bytes());
        }
        if flags & CLONE_CHILD_SETTID != 0 && child_tid.as_usize() != 0 {
            let _ = child_space.write_user(child_tid, &(child_pid as i32).to_le_bytes());
        }
        (
            parent.pid,
            parent.tgid,
            child_space,
            child_ctx,
            parent.cwd.clone(),
            parent.comm.clone(),
            parent.exe_path.clone(),
            if flags & CLONE_FILES != 0 {
                parent.fds.share()
            } else {
                parent.fds.fork_clone()
            },
            parent.priority,
            parent.sig_actions,
            parent.sig_mask,
            parent.altstack,
            parent.rlimits,
        )
    };
    state.next_pid += 1;
    let child = Process {
        pid: child_pid,
        tgid: if flags & CLONE_THREAD != 0 {
            parent_tgid
        } else {
            child_pid
        },
        ppid: parent_pid,
        state: ProcState::Runnable,
        exit_code: 0,
        space: Some(child_space),
        ctx: Some(Box::new(child_ctx)),
        cwd,
        comm,
        exe_path,
        fds,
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
        sig_actions: parent_sig_actions,
        sig_mask: parent_sig_mask,
        sig_pending: 0,
        sig_codes: [0; 65],
        sig_pids: [0; 65],
        altstack: parent_altstack,
        alarm_next_us: 0,
        alarm_interval_us: 0,
        clear_child_tid: if flags & CLONE_CHILD_CLEARTID != 0 {
            child_tid
        } else {
            UserAddr::default()
        },
        resched: false,
        suppress_resched: false,
        wake_grace: 0,
        jump_to_user: false,
        priority,
        in_queue: false,
        rlimits: parent_rlimits,
        robust_list: UserAddr::default(),
    };
    state.procs.insert(child_pid, Box::new(child));
    state.enqueue(current);
    state.enqueue(child_pid);
    if let Some(parent) = find_proc_mut(state, current) {
        parent.resched = true;
    }
    Ok(child_pid as isize)
}

fn exit_wait_status(code: i32) -> i32 {
    (code & 0xff) << 8
}

pub(super) fn shares_fd_table(state: &TaskManager, pid: usize) -> bool {
    let Some(proc) = find_proc(state, pid) else {
        return false;
    };
    state.procs.iter().any(|(&other, candidate)| {
        other != pid && candidate.state != ProcState::Zombie && candidate.fds.same(&proc.fds)
    })
}

pub fn exit_current(code: i32) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Ok(0);
    };
    let current = state.current;
    let mut parent_pid = 0usize;
    let mut is_thread = false;
    let mut closed = CloseEvents::default();
    let mut clear_tid = None;
    let mut robust_wakes = Vec::new();
    let shared = shares_fd_table(state, current);
    let mut retired = None;
    let mut replaced_deferred = None;
    if let Some(proc) = find_proc_mut(state, current) {
        is_thread = proc.tgid != proc.pid;
        if proc.clear_child_tid.as_usize() != 0 {
            clear_tid = proc
                .space
                .as_ref()
                .map(|space| (space.share(), proc.clear_child_tid));
            proc.clear_child_tid = UserAddr::default();
        }
        if proc.robust_list.as_usize() != 0 {
            let head = proc.robust_list;
            let tid = proc.pid;
            if let Some(space) = proc.space.as_ref() {
                wake_robust_list(space, head, tid, &mut robust_wakes);
            }
            proc.robust_list = UserAddr::default();
        }
        retired = proc.space.take();
        proc.state = ProcState::Zombie;
        proc.exit_code = exit_wait_status(code);
        proc.in_queue = false;
        proc.pending_pipe = None;
        if !shared {
            for object in proc.fds.drain() {
                closed.record(&object);
            }
        }
        parent_pid = proc.ppid;
    }
    if let Some(space) = retired {
        replaced_deferred = state.deferred_space.replace(space);
    }
    if parent_pid != 0 && !is_thread {
        let status = exit_wait_status(code).to_le_bytes();
        let mut woke_parent = false;
        if let Some(parent) = find_proc_mut(state, parent_pid) {
            if parent.state == ProcState::WaitingChild
                && (parent.wait_pid <= 0 || parent.wait_pid == current as i32)
            {
                if let Some(space) = parent.space.as_ref() {
                    if parent.wait_addr.as_usize() != 0 {
                        let _ = space.write_user(parent.wait_addr, &status);
                    }
                }
                if let Some(ctx) = parent.ctx.as_deref_mut() {
                    ctx.set_syscall_return(current as isize);
                }
                parent.state = ProcState::Runnable;
                parent.wait_pid = 0;
                parent.wait_addr = UserAddr::default();
                woke_parent = true;
            }
        }
        if woke_parent {
            // The exiting child is reaped as part of the wake-up.
            state.procs.remove(&current);
            state.enqueue(parent_pid);
        }
        notify_parent_sigchld(state, parent_pid);
    }
    drop(guard);
    if let Some(old) = replaced_deferred {
        drop(old);
    }
    closed.wake();
    for addr in robust_wakes {
        let _ = futex_wake_addr(addr, 1);
    }
    if let Some((space, addr)) = clear_tid {
        let _ = space.write_user(addr, &0i32.to_le_bytes());
        let _ = futex_wake_addr(addr.as_usize(), usize::MAX);
    }
    if is_thread {
        if let Some(state) = TASK_MANAGER.lock().as_mut() {
            state.procs.remove(&current);
        }
    }
    Ok(0)
}

pub fn wait4_current(pid: i32, status_addr: UserAddr, options: i32) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Err(Errno::ECHILD);
    };
    let current = state.current;
    let mut zombie = None;
    let mut has_child = false;
    for (&index, proc) in state.procs.iter() {
        if proc.ppid != current || (pid > 0 && pid != index as i32) {
            continue;
        }
        has_child = true;
        if proc.state == ProcState::Zombie {
            zombie = Some(index);
            break;
        }
    }
    if let Some(child_pid) = zombie {
        let code = find_proc(state, child_pid)
            .map(|proc| proc.exit_code)
            .unwrap_or(0);
        let status = code.to_le_bytes();
        if status_addr.as_usize() != 0 {
            let space = find_proc(state, current).and_then(|proc| proc.space.as_ref());
            let space = space.ok_or(Errno::EFAULT)?;
            if !space.write_user(status_addr, &status) {
                return Err(Errno::EFAULT);
            }
        }
        state.procs.remove(&child_pid);
        return Ok(child_pid as isize);
    }
    if !has_child {
        return Err(Errno::ECHILD);
    }
    if options & 1 != 0 {
        return Ok(0);
    }
    if let Some(proc) = find_proc_mut(state, current) {
        proc.state = ProcState::WaitingChild;
        proc.wait_pid = pid;
        proc.wait_addr = status_addr;
    }
    Ok(0)
}

// Busybox ash re-execs `/proc/self/exe` when execve returns ENOEXEC; procfs has no exe entry.
fn resolve_exec_path(path: &str) -> String {
    if path == "/proc/self/exe" {
        with_current_process(|proc| proc.exe_path.clone()).unwrap_or_else(|| String::from(path))
    } else {
        path.to_string()
    }
}

fn execve_current(path: &str, argv: &[String], envp: &[String]) -> SyscallResult {
    let cwd = with_current_process(|proc| proc.cwd.clone()).unwrap_or_else(|| "/".to_string());
    let canonical = normalize(&cwd, path);
    let mut load_path = resolve_exec_path(&canonical);
    let mut args: Vec<String> = argv.to_vec();
    let mut bytes = with_vfs(|vfs| vfs.read_file(&load_path))
        .flatten()
        .ok_or(Errno::ENOENT)?;
    let mut depth = 0usize;
    while bytes.starts_with(b"#!") {
        if depth >= 4 {
            return Err(Errno::EINVAL);
        }
        depth += 1;
        let line_end = bytes
            .iter()
            .position(|&byte| byte == b'\n' || byte == b'\r')
            .unwrap_or(bytes.len());
        let line = core::str::from_utf8(&bytes[2..line_end]).map_err(|_| Errno::EINVAL)?;
        let line = line.trim();
        let mut parts = line.splitn(2, char::is_whitespace);
        let interpreter = parts.next().unwrap_or("");
        if interpreter.is_empty() {
            return Err(Errno::EINVAL);
        }
        let optional_arg = parts.next().map(str::trim).filter(|arg| !arg.is_empty());
        let interpreter_path = normalize("/", interpreter);
        let mut next_args = Vec::with_capacity(args.len() + 3);
        next_args.push(interpreter_path.clone());
        if let Some(arg) = optional_arg {
            next_args.push(String::from(arg));
        }
        next_args.push(load_path.clone());
        if args.len() > 1 {
            next_args.extend(args.iter().skip(1).cloned());
        }
        args = next_args;
        load_path = resolve_exec_path(&interpreter_path);
        bytes = with_vfs(|vfs| vfs.read_file(&load_path))
            .flatten()
            .ok_or(Errno::ENOENT)?;
    }
    let mut read_file = |path: &str| with_vfs(|vfs| vfs.read_file(path)).flatten();
    let mut loaded = match load_elf(&bytes, &mut read_file) {
        Some(loaded) => loaded,
        None if is_elf(&bytes) => return Err(Errno::EINVAL),
        None => return Err(Errno::ENOEXEC),
    };
    let fallback = load_path.rsplit('/').next().unwrap_or(&load_path);
    let arg_refs: Vec<&str> = if args.is_empty() {
        alloc::vec![fallback]
    } else {
        args.iter().map(String::as_str).collect()
    };
    let env_refs: Vec<&str> = envp.iter().map(String::as_str).collect();
    let sp = setup_user_stack(&mut loaded, &arg_refs, &env_refs).ok_or(Errno::ENOMEM)?;
    let mut closed = CloseEvents::default();
    let retired_space: Option<SharedSpace>;
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
    let mut ctx = *proc.ctx.as_deref().ok_or(Errno::EINVAL)?;
    ctx.reset_user(loaded.entry, sp);
    retired_space = core::mem::replace(
        &mut proc.space,
        Some(SharedSpace::new(loaded.space, loaded.brk_start)),
    );
    let Some(new_space) = proc.space.as_ref() else {
        return Err(Errno::EFAULT);
    };
    new_space.activate();
    proc.set_ctx(&ctx);
    proc.jump_to_user = true;
    proc.sig_actions = [SigAction::default(); 65];
    proc.sig_pending = 0;
    proc.sig_codes = [0; 65];
    proc.sig_pids = [0; 65];
    proc.robust_list = UserAddr::default();
    proc.sigwait_set = 0;
    proc.sigwait_info = UserAddr::default();
    proc.sigwait_deadline_ms = 0;
    proc.sigsuspend_saved = 0;
    proc.sigsuspend_active = false;
    proc.altstack = SignalAltStack::default();
    proc.poll_active = false;
    proc.poll_deadline_ms = 0;
    proc.exe_path = load_path.clone();
    proc.comm = args
        .first()
        .cloned()
        .unwrap_or_else(|| load_path.clone())
        .rsplit('/')
        .next()
        .unwrap_or("process")
        .to_string();
    let cloexec = proc.fds.take_cloexec();
    for object in &cloexec {
        closed.record(object);
    }
    drop(guard);
    closed.wake();
    drop(retired_space);
    Ok(0)
}
