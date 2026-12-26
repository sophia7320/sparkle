//! Minimal cooperative process model for user programs.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, BinaryHeap};
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cmp::Ordering;

use ostd::hal::TrapFrame;
use ostd::mm::{AddressSpace, MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, UserPerm};
use ostd::sync::Mutex;
use ostd::task::enter_user_root_phys;

use crate::fs::vfs::{normalize, with_vfs};
use crate::syscall::{Errno, SyscallResult};
use crate::task::elf::{LoadedElf, is_elf, load_elf, setup_user_stack};

const MMAP_BASE: UserAddr = UserAddr::from_usize(0x0000_0000_4000_0000);
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MAX_FDS: usize = 1024;

#[derive(Clone)]
struct LazyVma {
    end: usize,
    perm: UserPerm,
}

#[derive(Clone)]
struct MmState {
    brk_start: UserAddr,
    brk: UserAddr,
    mmap_next: UserAddr,
    vmas: BTreeMap<usize, LazyVma>,
    resident: BTreeSet<usize>,
}

impl MmState {
    fn new(brk_start: UserAddr) -> Self {
        Self {
            brk_start,
            brk: brk_start,
            mmap_next: MMAP_BASE,
            vmas: BTreeMap::new(),
            resident: BTreeSet::new(),
        }
    }

    fn vma_perm(&self, page: usize) -> Option<UserPerm> {
        self.vmas
            .range(..=page)
            .next_back()
            .and_then(|(_, vma)| (page < vma.end).then_some(vma.perm))
    }

    fn remove_vmas_range(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let keys: Vec<usize> = self
            .vmas
            .range(..end)
            .filter_map(|(&key, vma)| (vma.end > start).then_some(key))
            .collect();
        for key in keys {
            let Some(vma) = self.vmas.remove(&key) else {
                continue;
            };
            if key < start {
                self.vmas.insert(key, LazyVma {
                    end: start,
                    perm: vma.perm,
                });
            }
            if vma.end > end {
                self.vmas.insert(end, LazyVma {
                    end: vma.end,
                    perm: vma.perm,
                });
            }
        }
    }

    fn set_vma_perms(&mut self, start: usize, end: usize, perm: UserPerm) {
        if start >= end {
            return;
        }
        let keys: Vec<usize> = self
            .vmas
            .range(..end)
            .filter_map(|(&key, vma)| (vma.end > start).then_some(key))
            .collect();
        for key in keys {
            let Some(vma) = self.vmas.remove(&key) else {
                continue;
            };
            if key < start {
                self.vmas.insert(key, LazyVma {
                    end: start,
                    perm: vma.perm,
                });
            }
            let overlap_start = key.max(start);
            let overlap_end = vma.end.min(end);
            if overlap_start < overlap_end {
                self.vmas.insert(overlap_start, LazyVma {
                    end: overlap_end,
                    perm,
                });
            }
            if vma.end > end {
                self.vmas.insert(end, LazyVma {
                    end: vma.end,
                    perm: vma.perm,
                });
            }
        }
    }

    fn overlaps(&self, start: usize, end: usize) -> bool {
        self.vmas
            .range(..end)
            .any(|(&key, vma)| key.max(start) < end && vma.end > start)
    }

    fn map_lazy_page(
        &mut self,
        space: &mut AddressSpace,
        page: usize,
        need: Option<UserPerm>,
    ) -> bool {
        if self.resident.contains(&page) {
            return false;
        }
        let Some(perm) = self.vma_perm(page) else {
            return false;
        };
        if perm.is_empty() {
            return false;
        }
        if let Some(need) = need {
            let allowed = if need == UserPerm::READ {
                perm.contains(UserPerm::READ) || perm.contains(UserPerm::WRITE)
            } else {
                perm.contains(need)
            };
            if !allowed {
                return false;
            }
        }
        if !space.map_user_page(UserAddr::from_usize(page), perm) {
            return false;
        }
        self.resident.insert(page);
        true
    }

    fn map_lazy_range(
        &mut self,
        space: &mut AddressSpace,
        addr: UserAddr,
        len: usize,
        need: UserPerm,
    ) -> bool {
        if len == 0 {
            return true;
        }
        let start = addr.as_usize();
        let Some(end) = start.checked_add(len) else {
            return false;
        };
        let mut page = start & !(PAGE_SIZE - 1);
        while page < end {
            if !self.resident.contains(&page) && self.vma_perm(page).is_some() {
                if !self.map_lazy_page(space, page, Some(need)) {
                    return false;
                }
            }
            let Some(next) = page.checked_add(PAGE_SIZE) else {
                return false;
            };
            page = next;
        }
        true
    }

    fn unmap_range(&mut self, space: &mut AddressSpace, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let resident: Vec<usize> = self.resident.range(start..end).copied().collect();
        for page in resident {
            space.unmap_user_page(UserAddr::from_usize(page));
            self.resident.remove(&page);
        }
        let gaps = gaps_in(&self.vmas, start, end);
        for (gap_start, gap_end) in gaps {
            let mut page = gap_start & !(PAGE_SIZE - 1);
            while page < gap_end {
                space.unmap_user_page(UserAddr::from_usize(page));
                let Some(next) = page.checked_add(PAGE_SIZE) else {
                    break;
                };
                page = next;
            }
        }
        self.remove_vmas_range(start, end);
    }

    fn mprotect_range(
        &mut self,
        space: &mut AddressSpace,
        start: usize,
        end: usize,
        perm: UserPerm,
    ) -> bool {
        let gaps = gaps_in(&self.vmas, start, end);
        self.set_vma_perms(start, end, perm);
        let resident: Vec<usize> = self.resident.range(start..end).copied().collect();
        for page in resident {
            if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                return false;
            }
        }
        for (gap_start, gap_end) in gaps {
            let mut page = gap_start & !(PAGE_SIZE - 1);
            while page < gap_end {
                if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                    return false;
                }
                let Some(next) = page.checked_add(PAGE_SIZE) else {
                    return false;
                };
                page = next;
            }
        }
        true
    }
}

fn gaps_in(vmas: &BTreeMap<usize, LazyVma>, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut gaps = Vec::new();
    let mut cursor = start;
    for (&vma_start, vma) in vmas.range(..end) {
        if vma.end <= start {
            continue;
        }
        let overlap_start = vma_start.max(start);
        if overlap_start > cursor {
            gaps.push((cursor, overlap_start.min(end)));
        }
        cursor = cursor.max(vma.end.min(end));
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        gaps.push((cursor, end));
    }
    gaps
}

struct SharedSpaceInner {
    space: Mutex<AddressSpace>,
    mm: Mutex<MmState>,
}

/// Shared address-space handle used by processes and threads.
pub struct SharedSpace(Arc<SharedSpaceInner>);

impl SharedSpace {
    pub fn new(space: AddressSpace, brk_start: UserAddr) -> Self {
        Self(Arc::new(SharedSpaceInner {
            space: Mutex::new(space),
            mm: Mutex::new(MmState::new(brk_start)),
        }))
    }

    pub fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    pub fn fork(&self) -> Option<Self> {
        let mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        let forked = space.fork()?;
        drop(space);
        Some(Self(Arc::new(SharedSpaceInner {
            space: Mutex::new(forked),
            mm: Mutex::new(mm.clone()),
        })))
    }

    pub fn activate(&self) {
        self.0.space.lock().activate();
    }

    pub fn root_phys_addr(&self) -> PhysAddr {
        self.0.space.lock().root_phys_addr()
    }

    pub fn read_user(&self, addr: UserAddr, data: &mut [u8]) -> bool {
        let len = data.len();
        self.with_user_read(addr, len, |buffers| {
            let mut dst = data.iter_mut();
            for buffer in buffers {
                for &byte in *buffer {
                    if let Some(slot) = dst.next() {
                        *slot = byte;
                    }
                }
            }
            dst.next().is_none()
        })
        .unwrap_or(false)
    }

    pub fn write_user(&self, addr: UserAddr, data: &[u8]) -> bool {
        let len = data.len();
        self.with_user_write(addr, len, |buffers| {
            let mut src = data.iter();
            for buffer in buffers {
                for slot in buffer.iter_mut() {
                    if let Some(&byte) = src.next() {
                        *slot = byte;
                    }
                }
            }
            src.next().is_none()
        })
        .unwrap_or(false)
    }

    pub fn with_user_read<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&[&[u8]]) -> R,
    ) -> Option<R> {
        let mut mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        if !mm.map_lazy_range(&mut space, addr, len, UserPerm::READ) {
            return None;
        }
        drop(mm);
        space.with_user_read(addr, len, f)
    }

    pub fn with_user_write<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R> {
        let mut mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        if !mm.map_lazy_range(&mut space, addr, len, UserPerm::WRITE) {
            return None;
        }
        drop(mm);
        space.with_user_write(addr, len, f)
    }

    pub fn handle_fault(&self, va: UserAddr) -> bool {
        let mut mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        if space.resolve_cow(va) {
            return true;
        }
        let page = va.as_usize() & !(PAGE_SIZE - 1);
        mm.map_lazy_page(&mut space, page, None)
    }

    pub fn handle_lazy_fault(&self, va: UserAddr) -> bool {
        let mut mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        let page = va.as_usize() & !(PAGE_SIZE - 1);
        mm.map_lazy_page(&mut space, page, None)
    }

    fn brk(&self, addr: UserAddr) -> Result<UserAddr, Errno> {
        let mut mm = self.0.mm.lock();
        if addr.as_usize() == 0 {
            return Ok(mm.brk);
        }
        if addr < mm.brk_start {
            return Ok(mm.brk);
        }
        if addr > mm.brk {
            let page = align_up_page(mm.brk).ok_or(Errno::ENOMEM)?;
            let end = align_up_page(addr).ok_or(Errno::ENOMEM)?;
            let mut space = self.0.space.lock();
            let mut current = page.as_usize();
            while current < end.as_usize() {
                if !space.map_user_page(
                    UserAddr::from_usize(current),
                    UserPerm::READ | UserPerm::WRITE,
                ) {
                    return Ok(mm.brk);
                }
                current += PAGE_SIZE;
            }
        }
        mm.brk = addr;
        Ok(addr)
    }

    fn mmap(
        &self,
        addr: UserAddr,
        len: usize,
        prot: usize,
        flags: usize,
        file_data: Option<&[u8]>,
        offset: usize,
    ) -> SyscallResult {
        if len == 0 || !addr.is_aligned_4k() || offset % PAGE_SIZE != 0 {
            return Err(Errno::EINVAL);
        }
        let page_count = len.div_ceil(PAGE_SIZE);
        let total = page_count.checked_mul(PAGE_SIZE).ok_or(Errno::ENOMEM)?;
        let perm = UserPerm::from_bits_truncate(prot as u8);

        let mut mm = self.0.mm.lock();
        let target = if addr.as_usize() == 0 {
            let base = align_up_page(mm.mmap_next).ok_or(Errno::ENOMEM)?;
            if base.checked_add(total).is_none() {
                return Err(Errno::ENOMEM);
            }
            base
        } else {
            let end = addr.checked_add(total).ok_or(Errno::ENOMEM)?;
            if flags & MAP_FIXED == 0 && mm.overlaps(addr.as_usize(), end.as_usize()) {
                let base = align_up_page(mm.mmap_next).ok_or(Errno::ENOMEM)?;
                if base.checked_add(total).is_none() {
                    return Err(Errno::ENOMEM);
                }
                base
            } else {
                addr
            }
        };
        let end = target.checked_add(total).ok_or(Errno::ENOMEM)?;
        let mut space = self.0.space.lock();
        if flags & MAP_FIXED != 0 {
            mm.unmap_range(&mut space, target.as_usize(), end.as_usize());
        }
        if let Some(data) = file_data {
            for page in (target.as_usize()..end.as_usize()).step_by(PAGE_SIZE) {
                if !space.map_user_page(UserAddr::from_usize(page), perm | UserPerm::WRITE) {
                    return Err(Errno::ENOMEM);
                }
            }
            if offset < data.len() {
                let available = data.len() - offset;
                let copy_len = core::cmp::min(available, total);
                if !space.write_user(target, &data[offset..offset + copy_len]) {
                    return Err(Errno::EFAULT);
                }
            }
            for page in (target.as_usize()..end.as_usize()).step_by(PAGE_SIZE) {
                if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                    return Err(Errno::EFAULT);
                }
            }
        } else {
            mm.vmas.insert(target.as_usize(), LazyVma {
                end: end.as_usize(),
                perm,
            });
        }
        mm.mmap_next = core::cmp::max(mm.mmap_next, end);
        Ok(target.as_usize() as isize)
    }

    fn munmap(&self, addr: UserAddr, len: usize) -> SyscallResult {
        if !addr.is_aligned_4k() || len == 0 {
            return Err(Errno::EINVAL);
        }
        let total = len
            .checked_add(PAGE_SIZE - 1)
            .map(|v| v & !(PAGE_SIZE - 1))
            .ok_or(Errno::EINVAL)?;
        let end = addr.checked_add(total).ok_or(Errno::EINVAL)?;
        let mut mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        mm.unmap_range(&mut space, addr.as_usize(), end.as_usize());
        Ok(0)
    }

    fn mprotect(&self, addr: UserAddr, len: usize, perm: UserPerm) -> SyscallResult {
        if !addr.is_aligned_4k() {
            return Err(Errno::EINVAL);
        }
        if len == 0 {
            return Ok(0);
        }
        let total = len
            .checked_add(PAGE_SIZE - 1)
            .map(|v| v & !(PAGE_SIZE - 1))
            .ok_or(Errno::EINVAL)?;
        let end = addr.checked_add(total).ok_or(Errno::EINVAL)?;
        let mut mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        if !mm.mprotect_range(&mut space, addr.as_usize(), end.as_usize(), perm) {
            return Err(Errno::EFAULT);
        }
        Ok(0)
    }
}

fn align_up_page(addr: UserAddr) -> Option<UserAddr> {
    let aligned = addr.as_usize().checked_add(PAGE_SIZE - 1)? & !(PAGE_SIZE - 1);
    Some(UserAddr::from_usize(aligned))
}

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
    Socket {
        read_id: usize,
        write_id: usize,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    Runnable,
    WaitingChild,
    WaitingPipe,
    Sleeping,
    WaitingFutex,
    Zombie,
}

pub struct PipeWait {
    pub id: usize,
    pub addr: UserAddr,
    pub len: usize,
    pub write: bool,
}

pub struct Process {
    pub pid: usize,
    pub tgid: usize,
    pub ppid: usize,
    pub state: ProcState,
    pub exit_code: i32,
    pub space: Option<SharedSpace>,
    pub ctx: Option<TrapFrame>,
    pub cwd: String,
    pub comm: String,
    pub exe_path: String,
    pub fds: Vec<Option<FdKind>>,
    pub wait_pid: i32,
    pub wait_addr: UserAddr,
    pub pending_pipe: Option<PipeWait>,
    pub sleep_until_ms: u64,
    pub futex_addr: usize,
    pub futex_deadline_ms: u64,
    pub clear_child_tid: UserAddr,
    pub resched: bool,
    pub jump_to_user: bool,
    pub priority: i32,
    pub in_queue: bool,
}

impl Process {
    fn new(pid: usize, ppid: usize, space: SharedSpace, ctx: Option<TrapFrame>, cwd: &str) -> Self {
        Self {
            pid,
            tgid: pid,
            ppid,
            state: ProcState::Runnable,
            exit_code: 0,
            space: Some(space),
            ctx,
            cwd: cwd.to_string(),
            comm: String::from("init"),
            exe_path: String::from("/init"),
            fds: alloc::vec![
                Some(FdKind::Stdin),
                Some(FdKind::Stdout),
                Some(FdKind::Stderr)
            ],
            wait_pid: 0,
            wait_addr: UserAddr::default(),
            pending_pipe: None,
            sleep_until_ms: 0,
            futex_addr: 0,
            futex_deadline_ms: 0,
            clear_child_tid: UserAddr::default(),
            resched: false,
            jump_to_user: false,
            priority: 0,
            in_queue: false,
        }
    }

    pub fn alloc_fd(&mut self, kind: FdKind) -> Result<usize, Errno> {
        if let Some(index) = self.fds.iter().position(Option::is_none) {
            self.fds[index] = Some(kind);
            return Ok(index);
        }
        if self.fds.len() >= MAX_FDS {
            return Err(Errno::EMFILE);
        }
        self.fds.try_reserve(1).map_err(|_| Errno::ENOMEM)?;
        let index = self.fds.len();
        self.fds.push(Some(kind));
        Ok(index)
    }

    pub fn alloc_fd_from(&mut self, min: usize, kind: FdKind) -> Result<usize, Errno> {
        if min >= MAX_FDS {
            return Err(Errno::EMFILE);
        }
        if let Some(index) = (min..self.fds.len()).find(|&index| self.fds[index].is_none()) {
            self.fds[index] = Some(kind);
            return Ok(index);
        }
        let index = core::cmp::max(min, self.fds.len());
        if index >= MAX_FDS {
            return Err(Errno::EMFILE);
        }
        self.fds
            .try_reserve(index + 1 - self.fds.len())
            .map_err(|_| Errno::ENOMEM)?;
        self.fds.resize(index + 1, None);
        self.fds[index] = Some(kind);
        Ok(index)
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

    pub fn set_fd(&mut self, fd: usize, kind: FdKind) -> Result<(), Errno> {
        if fd >= MAX_FDS {
            return Err(Errno::EBADF);
        }
        if self.fds.len() <= fd {
            let needed = fd + 1 - self.fds.len();
            self.fds.try_reserve(needed).map_err(|_| Errno::ENOMEM)?;
            self.fds.resize(fd + 1, None);
        }
        self.fds[fd] = Some(kind);
        Ok(())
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

static TASK_MANAGER: spin::Lazy<Mutex<Option<TaskManager>>> = spin::Lazy::new(|| Mutex::new(None));

fn load_init() -> Option<(LoadedElf, UserAddr)> {
    let bytes = with_vfs(|vfs| vfs.read_file("/init"))??;
    let mut read_file = |path: &str| with_vfs(|vfs| vfs.read_file(path)).flatten();
    let mut loaded = load_elf(&bytes, &mut read_file)?;
    let sp = setup_user_stack(&mut loaded, &["/init"])?;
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
        let Some(state) = guard.as_mut() else {
            log::error!("init: task manager is not initialized");
            crate::hal::exit(1)
        };
        let pid = 1usize;
        let proc = Box::new(Process::new(
            pid,
            0,
            SharedSpace::new(loaded.space, loaded.brk_start),
            None,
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
    enter_user_root_phys(root, entry, sp)
}

impl TaskManager {
    fn wake_timers(&mut self, now: u64) {
        let pids: Vec<(usize, bool)> = self
            .procs
            .iter()
            .filter_map(|(&pid, proc)| match proc.state {
                ProcState::Sleeping if proc.sleep_until_ms <= now => Some((pid, false)),
                ProcState::WaitingFutex
                    if proc.futex_deadline_ms != 0 && proc.futex_deadline_ms <= now =>
                {
                    Some((pid, true))
                }
                _ => None,
            })
            .collect();
        for (pid, timed_out) in pids {
            if let Some(proc) = self.procs.get_mut(&pid) {
                proc.state = ProcState::Runnable;
                proc.sleep_until_ms = 0;
                proc.futex_deadline_ms = 0;
                if timed_out {
                    if let Some(ctx) = proc.ctx.as_mut() {
                        ctx.set_syscall_return(Errno::ETIMEDOUT.as_isize());
                    }
                }
            }
            self.enqueue(pid);
        }
    }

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
            state.wake_timers(ostd::hal::current_time_ms());
            if let Some(pid) = state.dequeue_runnable() {
                state.current = pid;
                Some(pid)
            } else {
                let now = ostd::hal::current_time_ms();
                let earliest = state
                    .procs
                    .values()
                    .filter_map(|proc| match proc.state {
                        ProcState::Sleeping => Some(proc.sleep_until_ms),
                        ProcState::WaitingFutex if proc.futex_deadline_ms != 0 => {
                            Some(proc.futex_deadline_ms)
                        }
                        _ => None,
                    })
                    .min();
                if let Some(deadline) = earliest {
                    let wait_ms = deadline.saturating_sub(now).max(1);
                    drop(guard);
                    ostd::hal::busy_wait_ms(wait_ms);
                    let mut guard = TASK_MANAGER.lock();
                    if let Some(state) = guard.as_mut() {
                        let now = ostd::hal::current_time_ms();
                        let pids: Vec<(usize, bool)> = state
                            .procs
                            .iter()
                            .filter_map(|(&pid, proc)| match proc.state {
                                ProcState::Sleeping if proc.sleep_until_ms <= now => {
                                    Some((pid, false))
                                }
                                ProcState::WaitingFutex
                                    if proc.futex_deadline_ms != 0
                                        && proc.futex_deadline_ms <= now =>
                                {
                                    Some((pid, true))
                                }
                                _ => None,
                            })
                            .collect();
                        for (pid, timed_out) in pids {
                            if let Some(proc) = state.procs.get_mut(&pid) {
                                proc.state = ProcState::Runnable;
                                proc.sleep_until_ms = 0;
                                proc.futex_deadline_ms = 0;
                                if timed_out {
                                    if let Some(ctx) = proc.ctx.as_mut() {
                                        ctx.set_syscall_return(Errno::ETIMEDOUT.as_isize());
                                    }
                                }
                            }
                            state.enqueue(pid);
                        }
                    }
                    continue;
                }
                None
            }
        };
        if let Some(pid) = next {
            let mut guard = TASK_MANAGER.lock();
            let Some(state) = guard.as_mut() else {
                log::error!("scheduler: task manager missing");
                crate::hal::exit(1)
            };
            let Some(proc) = state.procs.get_mut(&pid) else {
                log::error!("scheduler: selected process {pid} missing");
                crate::hal::exit(1)
            };
            let Some(ctx) = proc.ctx else {
                log::error!("scheduler: process {pid} missing trap context");
                crate::hal::exit(1)
            };
            *frame = ctx;
            if let Some(space) = proc.space.as_ref() {
                space.activate();
            }
            return;
        }
        crate::hal::exit(0)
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

pub fn with_current_process<R>(f: impl FnOnce(&mut Process) -> R) -> Option<R> {
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut()?;
    let pid = state.current;
    let proc = state.procs.get_mut(&pid)?;
    Some(f(proc.as_mut()))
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
    let Some(proc) = state.procs.get_mut(&current) else {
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
                | ProcState::WaitingFutex => 'S',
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
        .is_some_and(|state| state.procs.contains_key(&pid))
}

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
) -> SyscallResult {
    if flags & CLONE_REPLACE != 0 {
        let path = path.ok_or(Errno::EINVAL)?;
        execve_current(path, argv)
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
    let (parent_pid, parent_tgid, child_space, child_ctx, cwd, comm, exe_path, fds, priority) = {
        let parent = state.procs.get(&current).ok_or(Errno::EINVAL)?;
        let parent_ctx = parent.ctx.ok_or(Errno::EINVAL)?;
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
            parent.fds.clone(),
            parent.priority,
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
        ctx: Some(child_ctx),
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
        clear_child_tid: if flags & CLONE_CHILD_CLEARTID != 0 {
            child_tid
        } else {
            UserAddr::default()
        },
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
    Ok(child_pid as isize)
}

fn wait_status(code: i32) -> [u8; 4] {
    (((code & 0xff) as u32) << 8).to_le_bytes()
}

pub fn has_pipe_writer(id: usize) -> bool {
    let guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_ref() else {
        return false;
    };
    state.procs.values().any(|proc| {
        proc.state != ProcState::Zombie
            && proc.fds.iter().flatten().any(|kind| match kind {
                FdKind::PipeWrite(writer) => *writer == id,
                FdKind::Socket { write_id, .. } => *write_id == id,
                _ => false,
            })
    })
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
    let Some(proc) = state.procs.get_mut(&current) else {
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
    state.procs.values().any(|proc| {
        proc.state != ProcState::Zombie
            && proc.fds.iter().flatten().any(|kind| match kind {
                FdKind::PipeRead(reader) => *reader == id,
                FdKind::Socket { read_id, .. } => *read_id == id,
                _ => false,
            })
    })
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
    let Some(proc) = state.procs.get_mut(&current) else {
        return false;
    };
    proc.state = ProcState::WaitingPipe;
    proc.pending_pipe = Some(PipeWait {
        id,
        addr: UserAddr::default(),
        len: 0,
        write: true,
    });
    if let Some(ctx) = proc.ctx.as_mut() {
        ctx.rewind_sepc(4);
    }
    true
}

pub fn wake_pipe_writers(id: usize) {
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
            (wait.write && wait.id == id).then_some(pid)
        })
    };
    let Some(pid) = waiter else {
        return;
    };
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return;
    };
    if let Some(proc) = state.procs.get_mut(&pid) {
        proc.state = ProcState::Runnable;
        proc.pending_pipe = None;
    }
    state.enqueue(pid);
}

/// Wakes readers waiting on `id` when data or writer EOF arrives.
pub fn wake_pipe_readers(id: usize) {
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
        let data = with_vfs(|vfs| {
            let mut buf = alloc::vec![0u8; count];
            let read = vfs.pipe_read(id, &mut buf)?;
            buf.truncate(read);
            Some(buf)
        })
        .flatten();
        let Some(data) = data else {
            return;
        };
        let eof = data.is_empty() && !has_pipe_writer(id);
        if data.is_empty() && !eof {
            return;
        }

        let mut guard = TASK_MANAGER.lock();
        let Some(state) = guard.as_mut() else {
            return;
        };
        let Some(proc) = state.procs.get_mut(&pid) else {
            return;
        };
        if !eof {
            let written = proc
                .space
                .as_ref()
                .is_some_and(|space| space.write_user(addr, &data));
            if let Some(ctx) = proc.ctx.as_mut() {
                ctx.set_syscall_return(if written {
                    data.len() as isize
                } else {
                    Errno::EFAULT.as_isize()
                });
            }
        } else if let Some(ctx) = proc.ctx.as_mut() {
            ctx.set_syscall_return(0);
        }
        proc.state = ProcState::Runnable;
        proc.pending_pipe = None;
        state.enqueue(pid);
        drop(guard);
        if !data.is_empty() {
            wake_pipe_writers(id);
        }
    }
}

pub fn exit_current(code: i32) -> SyscallResult {
    let mut guard = TASK_MANAGER.lock();
    let Some(state) = guard.as_mut() else {
        return Ok(0);
    };
    let current = state.current;
    let mut parent_pid = 0usize;
    let mut is_thread = false;
    let mut closed_pipes = Vec::new();
    let mut closed_reads = Vec::new();
    let mut clear_tid = None;
    if let Some(proc) = state.procs.get_mut(&current) {
        is_thread = proc.tgid != proc.pid;
        if proc.clear_child_tid.as_usize() != 0 {
            clear_tid = proc
                .space
                .as_ref()
                .map(|space| (space.share(), proc.clear_child_tid));
            proc.clear_child_tid = UserAddr::default();
        }
        proc.state = ProcState::Zombie;
        proc.exit_code = code & 0xff;
        proc.in_queue = false;
        proc.pending_pipe = None;
        if !is_thread {
            for kind in proc.fds.drain(..).flatten() {
                match kind {
                    FdKind::PipeWrite(id) => closed_pipes.push(id),
                    FdKind::PipeRead(id) => closed_reads.push(id),
                    FdKind::Socket { read_id, write_id } => {
                        closed_reads.push(read_id);
                        closed_pipes.push(write_id);
                    }
                    _ => {}
                }
            }
        }
        parent_pid = proc.ppid;
    }
    if parent_pid != 0 && !is_thread {
        let status = wait_status(code);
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
    drop(guard);
    for id in closed_pipes {
        wake_pipe_readers(id);
    }
    for id in closed_reads {
        wake_pipe_writers(id);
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

pub fn kill_pid(pid: i32, sig: i32) -> SyscallResult {
    if !(0..=64).contains(&sig) {
        return Err(Errno::EINVAL);
    }
    let mut closed_pipes = Vec::new();
    let mut closed_reads = Vec::new();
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
                    let (writers, readers) = kill_pid_locked(state, id, sig);
                    closed_pipes.extend(writers);
                    closed_reads.extend(readers);
                }
                drop(guard);
                for id in closed_pipes {
                    wake_pipe_readers(id);
                }
                for id in closed_reads {
                    wake_pipe_writers(id);
                }
                return Ok(0);
            }
            _ => return Err(Errno::ESRCH),
        };
        if !state.procs.contains_key(&target) {
            return Err(Errno::ESRCH);
        }
        if sig == 0 {
            return Ok(0);
        }
        (closed_pipes, closed_reads) = kill_pid_locked(state, target, sig);
    }
    for id in closed_pipes {
        wake_pipe_readers(id);
    }
    for id in closed_reads {
        wake_pipe_writers(id);
    }
    Ok(0)
}

fn kill_pid_locked(state: &mut TaskManager, pid: usize, sig: i32) -> (Vec<usize>, Vec<usize>) {
    let mut closed_pipes = Vec::new();
    let mut closed_reads = Vec::new();
    let (is_thread, parent_pid, exit_code) = {
        let Some(proc) = state.procs.get_mut(&pid) else {
            return (closed_pipes, closed_reads);
        };
        if proc.state == ProcState::Zombie {
            return (closed_pipes, closed_reads);
        }
        let is_thread = proc.tgid != proc.pid;
        proc.state = ProcState::Zombie;
        proc.exit_code = 128 + (sig & 0x7f);
        proc.in_queue = false;
        proc.pending_pipe = None;
        if !is_thread {
            for kind in proc.fds.drain(..).flatten() {
                match kind {
                    FdKind::PipeWrite(id) => closed_pipes.push(id),
                    FdKind::PipeRead(id) => closed_reads.push(id),
                    FdKind::Socket { read_id, write_id } => {
                        closed_reads.push(read_id);
                        closed_pipes.push(write_id);
                    }
                    _ => {}
                }
            }
        }
        (is_thread, proc.ppid, proc.exit_code)
    };
    if is_thread {
        state.procs.remove(&pid);
        return (closed_pipes, closed_reads);
    }
    if parent_pid != 0 {
        let status = wait_status(exit_code);
        let mut woke_parent = false;
        if let Some(parent) = state.procs.get_mut(&parent_pid) {
            if parent.state == ProcState::WaitingChild
                && (parent.wait_pid == -1 || parent.wait_pid == pid as i32)
            {
                if let Some(space) = parent.space.as_ref() {
                    if parent.wait_addr.as_usize() != 0 {
                        let _ = space.write_user(parent.wait_addr, &status);
                    }
                }
                if let Some(ctx) = parent.ctx.as_mut() {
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
    }
    (closed_pipes, closed_reads)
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
    if let Some(proc) = state.procs.get_mut(&current) {
        proc.state = ProcState::Sleeping;
        proc.sleep_until_ms = wake_at;
        if let Some(ctx) = proc.ctx.as_mut() {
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
    let Some(proc) = state.procs.get_mut(&current) else {
        return Err(Errno::EINVAL);
    };
    proc.state = ProcState::WaitingFutex;
    proc.futex_addr = addr.as_usize();
    proc.futex_deadline_ms = deadline;
    if let Some(ctx) = proc.ctx.as_mut() {
        ctx.set_syscall_return(0);
    }
    Ok(0)
}

fn futex_wake_addr(addr: usize, count: usize) -> SyscallResult {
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
        if let Some(proc) = state.procs.get_mut(&pid) {
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            if let Some(ctx) = proc.ctx.as_mut() {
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
        if let Some(proc) = state.procs.get_mut(&pid) {
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            if let Some(ctx) = proc.ctx.as_mut() {
                ctx.set_syscall_return(0);
            }
        }
        state.enqueue(pid);
    }
    let mute_n = core::cmp::min(requeue_count, pids.len());
    for pid in pids.into_iter().take(mute_n) {
        if let Some(proc) = state.procs.get_mut(&pid) {
            proc.futex_addr = new;
        }
    }
    Ok((wake_n + mute_n) as isize)
}

pub fn yield_current() -> SyscallResult {
    with_current_process(|proc| {
        proc.resched = true;
    });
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
        if proc.ppid != current || (pid != -1 && pid != index as i32) {
            continue;
        }
        has_child = true;
        if proc.state == ProcState::Zombie {
            zombie = Some(index);
            break;
        }
    }
    if let Some(child_pid) = zombie {
        let code = state
            .procs
            .get(&child_pid)
            .map(|proc| proc.exit_code)
            .unwrap_or(0);
        let status = wait_status(code);
        if status_addr.as_usize() != 0 {
            let space = state
                .procs
                .get(&current)
                .and_then(|proc| proc.space.as_ref());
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
    if let Some(proc) = state.procs.get_mut(&current) {
        proc.state = ProcState::WaitingChild;
        proc.wait_pid = pid;
        proc.wait_addr = status_addr;
    }
    Ok(0)
}

pub fn brk_current(addr: UserAddr) -> SyscallResult {
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.brk(addr).map(|brk| brk.as_usize() as isize)
    })
    .unwrap_or(Err(Errno::EINVAL))
}

pub fn mmap_current(
    addr: UserAddr,
    len: usize,
    prot: usize,
    flags: usize,
    fd: isize,
    offset: usize,
) -> SyscallResult {
    let (space, file_path) = {
        let mut guard = TASK_MANAGER.lock();
        let state = guard.as_mut().ok_or(Errno::EINVAL)?;
        let current = state.current;
        let proc = state.procs.get_mut(&current).ok_or(Errno::EINVAL)?;
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?.share();
        let file_path = if flags & MAP_ANONYMOUS != 0 {
            None
        } else if fd < 0 {
            return Err(Errno::EBADF);
        } else {
            match proc.get_fd(fd as usize) {
                Some(FdKind::File { path, .. }) => Some(path.clone()),
                _ => return Err(Errno::EBADF),
            }
        };
        (space, file_path)
    };
    let file_data = match file_path {
        Some(path) => match with_vfs(|vfs| vfs.read_file(&path)).flatten() {
            Some(data) => Some(data),
            // shortcut: unlinked open file mmap falls back to zero pages until inode refs
            None if !with_vfs(|vfs| vfs.exists(&path)).unwrap_or(false) => None,
            None => return Err(Errno::ENOENT),
        },
        None => None,
    };
    space.mmap(addr, len, prot, flags, file_data.as_deref(), offset)
}

pub fn munmap_current(addr: UserAddr, len: usize) -> SyscallResult {
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.munmap(addr, len)
    })
    .ok_or(Errno::EINVAL)?
}

pub fn mprotect_current(addr: UserAddr, len: usize, prot: usize) -> SyscallResult {
    let perm = UserPerm::from_bits_truncate(prot as u8);
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.mprotect(addr, len, perm)
    })
    .ok_or(Errno::EINVAL)?
}

// Busybox ash re-execs `/proc/self/exe` when execve returns ENOEXEC; procfs has no exe entry.
fn resolve_exec_path(path: &str) -> String {
    if path == "/proc/self/exe" {
        with_current_process(|proc| proc.exe_path.clone()).unwrap_or_else(|| String::from(path))
    } else {
        path.to_string()
    }
}

fn execve_current(path: &str, argv: &[String]) -> SyscallResult {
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
    let sp = if args.is_empty() {
        setup_user_stack(&mut loaded, &[fallback]).ok_or(Errno::ENOMEM)?
    } else {
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        setup_user_stack(&mut loaded, &arg_refs).ok_or(Errno::ENOMEM)?
    };
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let proc = state.procs.get_mut(&current).ok_or(Errno::EINVAL)?;
    let old_ctx = proc.ctx.ok_or(Errno::EINVAL)?;
    let mut ctx = old_ctx;
    ctx.reset_user(loaded.entry, sp);
    let old_space = core::mem::replace(
        &mut proc.space,
        Some(SharedSpace::new(loaded.space, loaded.brk_start)),
    );
    let Some(new_space) = proc.space.as_ref() else {
        return Err(Errno::EFAULT);
    };
    new_space.activate();
    drop(old_space);
    proc.ctx = Some(ctx);
    proc.jump_to_user = true;
    proc.exe_path = load_path.clone();
    proc.comm = args
        .first()
        .cloned()
        .unwrap_or_else(|| load_path.clone())
        .rsplit('/')
        .next()
        .unwrap_or("process")
        .to_string();
    Ok(0)
}
