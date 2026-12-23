//! Minimal cooperative process model for user programs.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;

use ostd::mm::{
    AddressSpace, MemoryAddr, TrapFrame, USER_PERM_EXEC, USER_PERM_READ, USER_PERM_WRITE,
    UserAddr, enter_user_root_phys,
};
use ostd::sync::Mutex;

use crate::fs::vfs::{normalize, with_vfs};
use crate::task::elf::{LoadedElf, load_elf, setup_user_stack};

pub const EINVAL: isize = -22;
pub const ENOMEM: isize = -12;
pub const EFAULT: isize = -14;
pub const ECHILD: isize = -10;
pub const ENOENT: isize = -2;

const MMAP_BASE: UserAddr = UserAddr::from_usize(0x0000_0000_4000_0000);

#[derive(Clone)]
pub enum FdKind {
    Stdin,
    Stdout,
    Stderr,
    File {
        path: String,
        offset: usize,
        readable: bool,
        writable: bool,
    },
    Dir {
        path: String,
        offset: usize,
    },
    PipeRead(usize),
    PipeWrite(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Runnable,
    WaitingChild,
    Zombie,
}

pub struct Process {
    pub pid: usize,
    pub ppid: usize,
    pub state: ProcState,
    pub exit_code: i32,
    pub space: Option<AddressSpace>,
    pub ctx: Option<TrapFrame>,
    pub cwd: String,
    pub fds: Vec<Option<FdKind>>,
    pub brk_start: UserAddr,
    pub brk: UserAddr,
    pub mmap_next: UserAddr,
    pub wait_pid: i32,
    pub wait_addr: UserAddr,
    pub resched: bool,
    pub jump_to_user: bool,
    pub priority: i32,
    pub in_queue: bool,
}

impl Process {
    fn new(
        pid: usize,
        ppid: usize,
        space: AddressSpace,
        ctx: Option<TrapFrame>,
        brk_start: UserAddr,
        cwd: &str,
    ) -> Self {
        Self {
            pid,
            ppid,
            state: ProcState::Runnable,
            exit_code: 0,
            space: Some(space),
            ctx,
            cwd: cwd.to_string(),
            fds: alloc::vec![
                Some(FdKind::Stdin),
                Some(FdKind::Stdout),
                Some(FdKind::Stderr)
            ],
            brk_start,
            brk: brk_start,
            mmap_next: MMAP_BASE,
            wait_pid: 0,
            wait_addr: UserAddr::default(),
            resched: false,
            jump_to_user: false,
            priority: 0,
            in_queue: false,
        }
    }

    pub fn alloc_fd(&mut self, kind: FdKind) -> usize {
        if let Some(index) = self.fds.iter().position(|fd| fd.is_none()) {
            self.fds[index] = Some(kind);
            return index;
        }
        let index = self.fds.len();
        self.fds.push(Some(kind));
        index
    }

    pub fn get_fd(&self, fd: usize) -> Option<&FdKind> {
        self.fds.get(fd)?.as_ref()
    }

    pub fn get_fd_mut(&mut self, fd: usize) -> Option<&mut FdKind> {
        self.fds.get_mut(fd)?.as_mut()
    }

    pub fn close_fd(&mut self, fd: usize) -> bool {
        match self.fds.get_mut(fd) {
            Some(slot) if slot.is_some() => {
                *slot = None;
                true
            }
            _ => false,
        }
    }

    pub fn set_fd(&mut self, fd: usize, kind: FdKind) -> bool {
        while self.fds.len() <= fd {
            self.fds.push(None);
        }
        self.fds[fd] = Some(kind);
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SchedEntry {
    priority: i32,
    seq: u64,
    pid: usize,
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

pub struct TaskManager {
    pub procs: BTreeMap<usize, Box<Process>>,
    pub queue: BinaryHeap<SchedEntry>,
    pub current: usize,
    pub next_pid: usize,
    pub next_seq: u64,
}

static TASK_MANAGER: Mutex<Option<TaskManager>> = Mutex::new(None);

fn load_init() -> Option<(LoadedElf, UserAddr)> {
    let bytes = with_vfs(|vfs| vfs.read_file("/init"))??;
    let loaded = load_elf(&bytes)?;
    let sp = setup_user_stack(&loaded.space, &["/init"])?;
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
        });
    }
    let entry = loaded.entry;
    let root = {
        let mut guard = TASK_MANAGER.lock();
        let state = guard.as_mut().unwrap();
        let pid = 1usize;
        let proc = Box::new(Process::new(
            pid,
            0,
            loaded.space,
            None,
            loaded.brk_start,
            "/",
        ));
        let space = proc.space.as_ref().unwrap();
        space.activate();
        let root = space.root_phys_addr();
        state.procs.insert(pid, proc);
        state.current = pid;
        root
    };
    enter_user_root_phys(root, entry, sp)
}

impl TaskManager {
    fn enqueue(&mut self, pid: usize) {
        let Some(proc) = self.procs.get_mut(&pid) else {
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

    fn dequeue_runnable(&mut self) -> Option<usize> {
        while let Some(entry) = self.queue.pop() {
            let Some(proc) = self.procs.get_mut(&entry.pid) else {
                continue;
            };
            proc.in_queue = false;
            if proc.state == ProcState::Runnable {
                return Some(entry.pid);
            }
        }
        None
    }
}

/// Saves the live trap frame before dispatching a syscall.
pub fn prepare_syscall(frame: &mut TrapFrame) {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    let current = state.current;
    if let Some(proc) = state.procs.get_mut(&current) {
        if let Some(space) = proc.space.as_ref() {
            space.activate();
        }
        proc.ctx = Some(*frame);
    }
}

/// Finalizes a syscall and switches to the next runnable process if needed.
pub fn finish_syscall(frame: &mut TrapFrame, result: isize) {
    loop {
        let next = {
            let mut guard = TASK_MANAGER.lock();
            let Some(state) = guard.as_mut() else {
                drop(guard);
                frame.set_syscall_return(result);
                return;
            };
            let current = state.current;
            let mut need_resched = false;
            let mut reschedule_current = false;
            if let Some(proc) = state.procs.get_mut(&current) {
                if proc.jump_to_user {
                    proc.jump_to_user = false;
                    if let Some(ctx) = proc.ctx {
                        *frame = ctx;
                    }
                    if let Some(space) = proc.space.as_ref() {
                        space.activate();
                    }
                    return;
                }
                if proc.state == ProcState::Runnable {
                    frame.set_syscall_return(result);
                    proc.ctx = Some(*frame);
                    if proc.resched {
                        proc.resched = false;
                        need_resched = true;
                        reschedule_current = true;
                    }
                } else {
                    need_resched = true;
                }
            } else {
                need_resched = true;
            }
            if !need_resched {
                return;
            }
            if reschedule_current {
                state.enqueue(current);
            }
            if let Some(pid) = state.dequeue_runnable() {
                state.current = pid;
                Some(pid)
            } else {
                None
            }
        };
        if let Some(pid) = next {
            let mut guard = TASK_MANAGER.lock();
            let state = guard.as_mut().unwrap();
            let proc = state.procs.get_mut(&pid).unwrap();
            let ctx = proc.ctx.expect("runnable process missing trap context");
            *frame = ctx;
            proc.space.as_ref().unwrap().activate();
            return;
        }
        crate::hal::exit(0)
    }
}

pub fn with_current_process<R>(f: impl FnOnce(&mut Process) -> R) -> Option<R> {
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut()?;
    let pid = state.current;
    let proc = state.procs.get_mut(&pid)?;
    Some(f(proc.as_mut()))
}

pub fn current_pid() -> isize {
    with_current_process(|proc| proc.pid as isize).unwrap_or(-1)
}

pub fn current_ppid() -> isize {
    with_current_process(|proc| proc.ppid as isize).unwrap_or(0)
}

pub fn fork_current(new_sp: Option<UserAddr>) -> isize {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return EINVAL;
    };
    let current = state.current;
    let child_pid = state.next_pid;
    let (parent_pid, child_space, child_ctx, cwd, fds, brk_start, brk, mmap_next, priority) = {
        let Some(parent) = state.procs.get(&current) else {
            return EINVAL;
        };
        let Some(parent_ctx) = parent.ctx else {
            return EINVAL;
        };
        let Some(parent_space) = parent.space.as_ref() else {
            return EINVAL;
        };
        let Some(child_space) = parent_space.fork() else {
            return ENOMEM;
        };
        let child_ctx = parent_ctx.fork_child(new_sp);
        (
            parent.pid,
            child_space,
            child_ctx,
            parent.cwd.clone(),
            parent.fds.clone(),
            parent.brk_start,
            parent.brk,
            parent.mmap_next,
            parent.priority,
        )
    };
    state.next_pid += 1;
    let child = Process {
        pid: child_pid,
        ppid: parent_pid,
        state: ProcState::Runnable,
        exit_code: 0,
        space: Some(child_space),
        ctx: Some(child_ctx),
        cwd,
        fds,
        brk_start,
        brk,
        mmap_next,
        wait_pid: 0,
        wait_addr: UserAddr::default(),
        resched: false,
        jump_to_user: false,
        priority,
        in_queue: false,
    };
    state.procs.insert(child_pid, Box::new(child));
    state.enqueue(child_pid);
    if let Some(parent) = state.procs.get_mut(&current) {
        parent.resched = true;
    }
    child_pid as isize
}

pub fn exit_current(code: i32) -> isize {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return 0;
    };
    let current = state.current;
    let mut parent_pid = 0usize;
    if let Some(proc) = state.procs.get_mut(&current) {
        proc.state = ProcState::Zombie;
        proc.exit_code = code & 0xff;
        proc.in_queue = false;
        parent_pid = proc.ppid;
    }
    if parent_pid != 0 {
        let status = (((code & 0xff) as u32) << 8).to_le_bytes();
        let mut woke_parent = false;
        if let Some(parent) = state.procs.get_mut(&parent_pid) {
            if parent.state == ProcState::WaitingChild
                && (parent.wait_pid == -1 || parent.wait_pid == current as i32)
            {
                if let Some(space) = parent.space.as_ref() {
                    if parent.wait_addr.as_usize() != 0 {
                        let _ = space.write_user(parent.wait_addr, &status);
                    }
                }
                if let Some(ctx) = parent.ctx.as_mut() {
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
    }
    0
}

pub fn yield_current() -> isize {
    with_current_process(|proc| {
        proc.resched = true;
    });
    0
}

pub fn wait4_current(pid: i32, status_addr: UserAddr, _options: i32) -> isize {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return ECHILD;
    };
    let current = state.current;
    let mut zombie = None;
    let mut has_child = false;
    for (&index, proc) in state.procs.iter() {
        if proc.ppid == current {
            let matches = pid == -1 || pid == index as i32;
            if matches {
                has_child = true;
                if proc.state == ProcState::Zombie {
                    zombie = Some(index);
                    break;
                }
            }
        }
    }
    if let Some(child_pid) = zombie {
        let code = state
            .procs
            .get(&child_pid)
            .map(|proc| proc.exit_code)
            .unwrap_or(0);
        let status = (((code & 0xff) as u32) << 8).to_le_bytes();
        if status_addr.as_usize() != 0 {
            let space = state
                .procs
                .get(&current)
                .and_then(|proc| proc.space.as_ref());
            let Some(space) = space else {
                return EFAULT;
            };
            if !space.write_user(status_addr, &status) {
                return EFAULT;
            }
        }
        state.procs.remove(&child_pid);
        return child_pid as isize;
    }
    if !has_child {
        return ECHILD;
    }
    if let Some(proc) = state.procs.get_mut(&current) {
        proc.state = ProcState::WaitingChild;
        proc.wait_pid = pid;
        proc.wait_addr = status_addr;
    }
    0
}

pub fn brk_current(addr: UserAddr) -> isize {
    with_current_process(|proc| {
        if addr.as_usize() == 0 {
            return proc.brk.as_usize() as isize;
        }
        if addr < proc.brk_start {
            return proc.brk.as_usize() as isize;
        }
        let Some(space) = proc.space.as_mut() else {
            return -1;
        };
        if addr > proc.brk {
            let mut page = UserAddr::from_usize((proc.brk.as_usize() + 4095) & !4095);
            let end = UserAddr::from_usize((addr.as_usize() + 4095) & !4095);
            while page < end {
                if !space.map_user_page(page, USER_PERM_READ | USER_PERM_WRITE) {
                    return proc.brk.as_usize() as isize;
                }
                page += 4096;
            }
        }
        proc.brk = addr;
        proc.brk.as_usize() as isize
    })
    .unwrap_or(-1)
}

pub fn mmap_current(
    addr: UserAddr,
    len: usize,
    prot: usize,
    _flags: usize,
    fd: isize,
    offset: usize,
) -> isize {
    if len == 0 || addr.as_usize() % 4096 != 0 || offset % 4096 != 0 {
        return -1;
    }
    let Some(page_count) = len.checked_add(4095).map(|v| v / 4096) else {
        return -1;
    };
    let Some(total) = page_count.checked_mul(4096) else {
        return -1;
    };
    let mut perm = 0u8;
    if prot & 1 != 0 {
        perm |= USER_PERM_READ;
    }
    if prot & 2 != 0 {
        perm |= USER_PERM_WRITE;
    }
    if prot & 4 != 0 {
        perm |= USER_PERM_EXEC;
    }

    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return -1;
    };
    let current = state.current;
    let Some(proc) = state.procs.get_mut(&current) else {
        return -1;
    };
    let target = if addr.as_usize() == 0 {
        let base = proc.mmap_next.align_up_4k();
        if base.checked_add(total).is_none() {
            return -1;
        }
        base
    } else {
        addr
    };

    let file_data = if fd >= 0 {
        if let Some(FdKind::File { path, .. }) = proc.get_fd(fd as usize) {
            let path = path.clone();
            with_vfs(|vfs| vfs.read_file(&path)).flatten()
        } else {
            None
        }
    } else {
        None
    };

    let Some(space) = proc.space.as_mut() else {
        return -1;
    };
    let end = target.add(total);
    let mut page = target;
    while page < end {
        if !space.map_user_page(page, perm | USER_PERM_WRITE) {
            return -1;
        }
        page += 4096;
    }
    if let Some(data) = file_data {
        if offset < data.len() {
            let available = data.len() - offset;
            let copy_len = core::cmp::min(available, total);
            if !space.write_user(target, &data[offset..offset + copy_len]) {
                return -1;
            }
        }
    }
    let mut page = target;
    while page < end {
        if !space.set_user_page_perm(page, perm) {
            return -1;
        }
        page += 4096;
    }
    proc.mmap_next = end;
    target.as_usize() as isize
}

pub fn munmap_current(addr: UserAddr, len: usize) -> isize {
    if addr.as_usize() % 4096 != 0 || len == 0 {
        return EINVAL;
    }
    let Some(total) = len.checked_add(4095).map(|v| v & !4095) else {
        return EINVAL;
    };
    with_current_process(|proc| {
        let Some(space) = proc.space.as_mut() else {
            return EINVAL;
        };
        let end = addr.add(total);
        let mut page = addr;
        while page < end {
            space.unmap_user_page(page);
            page += 4096;
        }
        0
    })
    .unwrap_or(EINVAL)
}

pub fn execve_current(path: &str) -> isize {
    let cwd = with_current_process(|proc| proc.cwd.clone()).unwrap_or_else(|| "/".to_string());
    let canonical = normalize(&cwd, path);
    let Some(bytes) = with_vfs(|vfs| vfs.read_file(&canonical)).flatten() else {
        return ENOENT;
    };
    let Some(loaded) = load_elf(&bytes) else {
        return EINVAL;
    };
    let arg0 = canonical.rsplit('/').next().unwrap_or(&canonical);
    let Some(sp) = setup_user_stack(&loaded.space, &[arg0]) else {
        return ENOMEM;
    };
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return EINVAL;
    };
    let current = state.current;
    let Some(proc) = state.procs.get_mut(&current) else {
        return EINVAL;
    };
    let Some(old_ctx) = proc.ctx else {
        return EINVAL;
    };
    let mut ctx = old_ctx;
    ctx.reset_user(loaded.entry, sp);
    let old_space = core::mem::replace(&mut proc.space, Some(loaded.space));
    proc.space.as_ref().unwrap().activate();
    drop(old_space);
    proc.ctx = Some(ctx);
    proc.brk_start = loaded.brk_start;
    proc.brk = loaded.brk_start;
    proc.mmap_next = MMAP_BASE;
    proc.jump_to_user = true;
    0
}
