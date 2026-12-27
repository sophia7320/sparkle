//! Minimal cooperative process model for user programs.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet, BinaryHeap};
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use ostd::hal::{
    RT_SIGFRAME_SIZE, RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_VA, SignalAltStack, SignalInfo,
    TrapFrame, USER_STACK_PAGES, USER_STACK_TOP, decode_rt_sigframe, encode_rt_sigframe,
};
use ostd::mm::{AddressSpace, FrameTracker, MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, UserPerm};
use ostd::sync::Mutex;
use ostd::task::enter_user_root_phys;

use crate::fs::fd::{CloseEvents, FdTable, FileObject};
use crate::fs::vfs::{normalize, with_vfs};
use crate::syscall::{Errno, SyscallResult};
use crate::task::elf::{LoadedElf, USER_STACK_EAGER_PAGES, is_elf, load_elf, setup_user_stack};

const MMAP_BASE: UserAddr = UserAddr::from_usize(0x0000_0000_4000_0000);
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MAP_NORESERVE: usize = 0x4000;
// A single committed demand allocation stays bounded so oversized allocations
// fail with ENOMEM instead of exhausting the shared frame pool.
const MAX_SINGLE_ALLOC_BYTES: usize = 20 * 1024 * 1024;
const SHM_IPC_CREAT: usize = 0o1000;
const SHM_IPC_RMID: usize = 0;
const SHM_RDONLY: usize = 0o10000;

const RLIMIT_COUNT: usize = 16;
const RLIMIT_STACK: usize = 3;
pub const RLIMIT_NOFILE: usize = 7;
const RLIM_INFINITY: u64 = u64::MAX;
const DEFAULT_STACK_RLIMIT: u64 = 8 * 1024 * 1024;
const DEFAULT_NOFILE_RLIMIT: u64 = 1024;

const FUTEX_TID_MASK: u32 = 0x3fff_ffff;
const FUTEX_OWNER_DIED: u32 = 0x4000_0000;
const FUTEX_WAITERS: u32 = 0x8000_0000;
const ROBUST_LIST_HEAD_SIZE: usize = 24;
const ROBUST_LIST_LIMIT: usize = 128;

fn default_rlimits() -> [(u64, u64); RLIMIT_COUNT] {
    let mut limits = [(RLIM_INFINITY, RLIM_INFINITY); RLIMIT_COUNT];
    limits[RLIMIT_STACK] = (DEFAULT_STACK_RLIMIT, RLIM_INFINITY);
    limits[RLIMIT_NOFILE] = (DEFAULT_NOFILE_RLIMIT, DEFAULT_NOFILE_RLIMIT);
    limits
}

fn unmap_mapped_pages(space: &mut AddressSpace, start: usize, end: usize) {
    let mut page = start;
    while page < end {
        space.unmap_user_page(UserAddr::from_usize(page));
        let Some(next) = page.checked_add(PAGE_SIZE) else {
            break;
        };
        page = next;
    }
}

fn next_mmap_addr(base: UserAddr, total: usize) -> Option<UserAddr> {
    let mut start = align_up_page(base)?.as_usize();
    let (kernel_start, kernel_end) = ostd::hal::kernel_identity_range();
    let kernel_start = kernel_start.as_usize();
    let kernel_end = kernel_end.as_usize();
    if start < kernel_end && start.checked_add(total)? > kernel_start {
        start = align_up_page(UserAddr::from_usize(kernel_end))?.as_usize();
    }
    let end = start.checked_add(total)?;
    if end > ostd::hal::USER_VA_LIMIT {
        return None;
    }
    Some(UserAddr::from_usize(start))
}

fn allocate_mmap_addr(mm: &MmState, total: usize) -> Option<UserAddr> {
    let mut candidate = mm.mmap_next;
    loop {
        let start = next_mmap_addr(candidate, total)?;
        let end = start.checked_add(total)?;
        if !mm.overlaps(start.as_usize(), end.as_usize()) {
            return Some(start);
        }
        candidate = UserAddr::from_usize(end.as_usize());
    }
}

fn overlaps_kernel_identity(start: usize, end: usize) -> bool {
    let (kernel_start, kernel_end) = ostd::hal::kernel_identity_range();
    start < kernel_end.as_usize() && end > kernel_start.as_usize()
}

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
    shm_regions: BTreeMap<usize, usize>,
}

impl MmState {
    fn new(brk_start: UserAddr) -> Self {
        Self {
            brk_start,
            brk: brk_start,
            mmap_next: MMAP_BASE,
            vmas: BTreeMap::new(),
            resident: BTreeSet::new(),
            shm_regions: BTreeMap::new(),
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
        let shm: Vec<(usize, usize)> = self
            .shm_regions
            .range(..end)
            .filter_map(|(&rstart, &rend)| {
                (rend > start).then_some((rstart.max(start), rend.min(end)))
            })
            .collect();
        for (shm_start, shm_end) in shm {
            unmap_mapped_pages(space, shm_start, shm_end);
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
    root: usize,
    space: Mutex<AddressSpace>,
    mm: Mutex<MmState>,
}

static ACTIVE_ROOT: AtomicU64 = AtomicU64::new(0);

impl Drop for SharedSpaceInner {
    fn drop(&mut self) {
        let root = self.root as u64;
        if ACTIVE_ROOT.load(AtomicOrdering::Relaxed) == root {
            ACTIVE_ROOT.store(0, AtomicOrdering::Relaxed);
        }
    }
}

/// Shared address-space handle used by processes and threads.
pub struct SharedSpace(Arc<SharedSpaceInner>);

impl SharedSpace {
    pub fn new(space: AddressSpace, brk_start: UserAddr) -> Self {
        let mut mm = MmState::new(brk_start);
        let stack_top = USER_STACK_TOP.as_usize();
        let stack_start = stack_top.saturating_sub(USER_STACK_PAGES * PAGE_SIZE);
        let eager_pages = core::cmp::min(USER_STACK_EAGER_PAGES, USER_STACK_PAGES);
        let eager_start = stack_top.saturating_sub(eager_pages * PAGE_SIZE);
        if stack_start < eager_start {
            mm.vmas.insert(stack_start, LazyVma {
                end: eager_start,
                perm: UserPerm::READ | UserPerm::WRITE,
            });
        }
        for page in (eager_start..stack_top).step_by(PAGE_SIZE) {
            mm.resident.insert(page);
        }
        let root = space.root_phys_addr().as_usize();
        Self(Arc::new(SharedSpaceInner {
            root,
            space: Mutex::new(space),
            mm: Mutex::new(mm),
        }))
    }

    pub fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    pub fn fork(&self) -> Option<Self> {
        let mm = self.0.mm.lock();
        let mut space = self.0.space.lock();
        let forked = space.fork()?;
        let root = forked.root_phys_addr().as_usize();
        drop(space);
        Some(Self(Arc::new(SharedSpaceInner {
            root,
            space: Mutex::new(forked),
            mm: Mutex::new(mm.clone()),
        })))
    }

    pub fn activate(&self) {
        let root = self.0.root as u64;
        if ACTIVE_ROOT.load(AtomicOrdering::Relaxed) == root {
            return;
        }
        self.0.space.lock().activate();
        ACTIVE_ROOT.store(root, AtomicOrdering::Relaxed);
    }

    pub fn root_phys_addr(&self) -> PhysAddr {
        PhysAddr::from_usize(self.0.root)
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
            let delta = addr.as_usize().saturating_sub(mm.brk.as_usize());
            if delta > MAX_SINGLE_ALLOC_BYTES || addr.as_usize() > ostd::hal::USER_VA_LIMIT {
                return Ok(mm.brk);
            }
            let page = align_up_page(mm.brk).ok_or(Errno::ENOMEM)?;
            let end = align_up_page(addr).ok_or(Errno::ENOMEM)?;
            let mut space = self.0.space.lock();
            let mut current = page.as_usize();
            while current < end.as_usize() {
                if !space.map_user_page(
                    UserAddr::from_usize(current),
                    UserPerm::READ | UserPerm::WRITE,
                ) {
                    unmap_mapped_pages(&mut space, page.as_usize(), current);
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
        let reserved = prot == 0 || flags & MAP_NORESERVE != 0;
        if !reserved && total > MAX_SINGLE_ALLOC_BYTES {
            return Err(Errno::ENOMEM);
        }
        let perm = UserPerm::from_bits_truncate(prot as u8);

        let mut mm = self.0.mm.lock();
        let fixed = flags & MAP_FIXED != 0 && addr.as_usize() != 0;
        let target = if fixed {
            addr
        } else if addr.as_usize() != 0 {
            let end = addr.checked_add(total).ok_or(Errno::ENOMEM)?;
            if mm.overlaps(addr.as_usize(), end.as_usize()) {
                allocate_mmap_addr(&mm, total).ok_or(Errno::ENOMEM)?
            } else {
                addr
            }
        } else {
            allocate_mmap_addr(&mm, total).ok_or(Errno::ENOMEM)?
        };
        let end = target.checked_add(total).ok_or(Errno::ENOMEM)?;
        if end.as_usize() > ostd::hal::USER_VA_LIMIT
            || overlaps_kernel_identity(target.as_usize(), end.as_usize())
        {
            return Err(Errno::ENOMEM);
        }
        let mut space = self.0.space.lock();
        if flags & MAP_FIXED != 0 {
            mm.unmap_range(&mut space, target.as_usize(), end.as_usize());
        }
        if let Some(data) = file_data {
            let mut mapped_end = target.as_usize();
            for page in (target.as_usize()..end.as_usize()).step_by(PAGE_SIZE) {
                if !space.map_user_page(UserAddr::from_usize(page), perm | UserPerm::WRITE) {
                    unmap_mapped_pages(&mut space, target.as_usize(), mapped_end);
                    return Err(Errno::ENOMEM);
                }
                mapped_end = page + PAGE_SIZE;
            }
            if offset < data.len() {
                let available = data.len() - offset;
                let copy_len = core::cmp::min(available, total);
                if !space.write_user(target, &data[offset..offset + copy_len]) {
                    unmap_mapped_pages(&mut space, target.as_usize(), end.as_usize());
                    return Err(Errno::EFAULT);
                }
            }
            for page in (target.as_usize()..end.as_usize()).step_by(PAGE_SIZE) {
                if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                    unmap_mapped_pages(&mut space, target.as_usize(), end.as_usize());
                    return Err(Errno::EFAULT);
                }
            }
        } else {
            mm.vmas.insert(target.as_usize(), LazyVma {
                end: end.as_usize(),
                perm,
            });
        }
        if addr.as_usize() == 0 {
            mm.mmap_next = core::cmp::max(mm.mmap_next, end);
        }
        Ok(target.as_usize() as isize)
    }

    fn attach_shared(
        &self,
        frames: &[Arc<FrameTracker>],
        perm: UserPerm,
        addr_hint: UserAddr,
    ) -> SyscallResult {
        if frames.is_empty() {
            return Err(Errno::EINVAL);
        }
        let total = frames.len().checked_mul(PAGE_SIZE).ok_or(Errno::ENOMEM)?;
        let mut mm = self.0.mm.lock();
        if addr_hint.as_usize() != 0 {
            let start = addr_hint.as_usize() & !(PAGE_SIZE - 1);
            let end = start.checked_add(total).ok_or(Errno::EINVAL)?;
            if end > ostd::hal::USER_VA_LIMIT
                || overlaps_kernel_identity(start, end)
                || mm.overlaps(start, end)
            {
                return Err(Errno::EINVAL);
            }
        }
        let target = if addr_hint.as_usize() == 0 {
            allocate_mmap_addr(&mm, total).ok_or(Errno::ENOMEM)?
        } else {
            UserAddr::from_usize(addr_hint.as_usize() & !(PAGE_SIZE - 1))
        };
        let end = target.checked_add(total).ok_or(Errno::ENOMEM)?;
        if end.as_usize() > ostd::hal::USER_VA_LIMIT
            || overlaps_kernel_identity(target.as_usize(), end.as_usize())
        {
            return Err(Errno::ENOMEM);
        }
        let mut space = self.0.space.lock();
        let mut mapped_end = target.as_usize();
        for (index, frame) in frames.iter().enumerate() {
            let Some(page) = target
                .as_usize()
                .checked_add(index * PAGE_SIZE)
                .map(UserAddr::from_usize)
            else {
                unmap_mapped_pages(&mut space, target.as_usize(), mapped_end);
                return Err(Errno::ENOMEM);
            };
            if !space.map_shared_frame(page, perm, Arc::clone(frame)) {
                unmap_mapped_pages(&mut space, target.as_usize(), mapped_end);
                return Err(Errno::ENOMEM);
            }
            mapped_end += PAGE_SIZE;
        }
        mm.vmas.insert(target.as_usize(), LazyVma {
            end: end.as_usize(),
            perm,
        });
        mm.shm_regions.insert(target.as_usize(), end.as_usize());
        mm.mmap_next = core::cmp::max(mm.mmap_next, end);
        Ok(target.as_usize() as isize)
    }

    fn detach_shared(&self, addr: UserAddr) -> SyscallResult {
        if !addr.is_aligned_4k() {
            return Err(Errno::EINVAL);
        }
        let mut mm = self.0.mm.lock();
        let Some(end) = mm.shm_regions.remove(&addr.as_usize()) else {
            return Err(Errno::EINVAL);
        };
        let mut space = self.0.space.lock();
        unmap_mapped_pages(&mut space, addr.as_usize(), end);
        let resident: Vec<usize> = mm.resident.range(addr.as_usize()..end).copied().collect();
        for page in resident {
            mm.resident.remove(&page);
        }
        mm.remove_vmas_range(addr.as_usize(), end);
        Ok(0)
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

const SIGKILL: i32 = 9;
const SIGSEGV: i32 = 11;
const SIGCHLD: i32 = 17;
const SIGALRM: i32 = 14;
const SIGSTOP: i32 = 19;

fn sig_bit(signo: i32) -> u64 {
    if (1..=64).contains(&signo) {
        1u64 << (signo - 1)
    } else {
        0
    }
}

fn default_ignored(signo: i32) -> bool {
    matches!(signo, 17 | 18 | 23 | 28)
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
    deferred_space: Option<SharedSpace>,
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

impl TaskManager {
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

fn interrupt_blocked_proc(proc: &mut Process) -> bool {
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

fn deliver_pending_locked(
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

fn resume_process_locked(
    state: &mut TaskManager,
    pid: usize,
    frame: &mut TrapFrame,
    closed: &mut CloseEvents,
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
    if let Some(space) = state.deferred_space.take() {
        drop(space);
    }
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
            let alive = {
                let mut guard = TASK_MANAGER.lock();
                let Some(state) = guard.as_mut() else {
                    log::error!("scheduler: task manager missing");
                    crate::hal::exit(1)
                };
                resume_process_locked(state, pid, frame, &mut closed)
            };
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
            let alive = {
                let mut guard = TASK_MANAGER.lock();
                let Some(state) = guard.as_mut() else {
                    log::error!("scheduler: task manager missing");
                    crate::hal::exit(1)
                };
                resume_process_locked(state, pid, frame, &mut closed)
            };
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

fn complete_sigwait_locked(proc: &mut Process) -> bool {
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

fn shares_fd_table(state: &TaskManager, pid: usize) -> bool {
    let Some(proc) = find_proc(state, pid) else {
        return false;
    };
    state.procs.iter().any(|(&other, candidate)| {
        other != pid && candidate.state != ProcState::Zombie && candidate.fds.same(&proc.fds)
    })
}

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

fn wake_robust_list(space: &SharedSpace, head: UserAddr, tid: usize, wakes: &mut Vec<usize>) {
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
        if let Some(old) = state.deferred_space.replace(space) {
            drop(old);
        }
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

fn notify_parent_sigchld(state: &mut TaskManager, parent_pid: usize) {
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
        if let Some(proc) = find_proc_mut(state, pid) {
            let net_wait = proc.futex_addr == crate::net::WAKE_ID;
            proc.state = ProcState::Runnable;
            proc.futex_addr = 0;
            proc.futex_deadline_ms = 0;
            proc.wake_grace = 4;
            if !net_wait {
                if let Some(ctx) = proc.ctx.as_deref_mut() {
                    ctx.set_syscall_return(0);
                }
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
    Ok(0)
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

pub fn brk_current(addr: UserAddr) -> SyscallResult {
    with_current_process(|proc| {
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?;
        space.brk(addr).map(|brk| brk.as_usize() as isize)
    })
    .unwrap_or(Err(Errno::EINVAL))
}

struct ShmSegment {
    key: i32,
    size: usize,
    frames: Vec<Arc<FrameTracker>>,
}

struct ShmTable {
    next_id: i32,
    segments: BTreeMap<i32, ShmSegment>,
}

static SHM_TABLE: spin::Lazy<Mutex<ShmTable>> = spin::Lazy::new(|| {
    Mutex::new(ShmTable {
        next_id: 1,
        segments: BTreeMap::new(),
    })
});

pub fn shmget(key: i32, size: usize, flags: usize) -> SyscallResult {
    let size = size
        .checked_add(PAGE_SIZE - 1)
        .map(|value| value & !(PAGE_SIZE - 1))
        .ok_or(Errno::EINVAL)?;
    if size == 0 {
        return Err(Errno::EINVAL);
    }
    if size > MAX_SINGLE_ALLOC_BYTES {
        return Err(Errno::ENOMEM);
    }
    let mut table = SHM_TABLE.lock();
    if key != 0 {
        if let Some((&id, segment)) = table.segments.iter().find(|(_, seg)| seg.key == key) {
            if segment.size < size {
                return Err(Errno::EINVAL);
            }
            return Ok(id as isize);
        }
        if flags & SHM_IPC_CREAT == 0 {
            return Err(Errno::ENOENT);
        }
    }
    let pages = size / PAGE_SIZE;
    let mut frames = Vec::new();
    frames.try_reserve(pages).map_err(|_| Errno::ENOMEM)?;
    for _ in 0..pages {
        let Some(frame) = FrameTracker::alloc_zeroed(1) else {
            return Err(Errno::ENOMEM);
        };
        frames.push(Arc::new(frame));
    }
    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1).max(1);
    table.segments.insert(id, ShmSegment { key, size, frames });
    Ok(id as isize)
}

pub fn shmat(shmid: i32, shmaddr: UserAddr, flags: usize) -> SyscallResult {
    let frames = {
        let table = SHM_TABLE.lock();
        let Some(segment) = table.segments.get(&shmid) else {
            return Err(Errno::EINVAL);
        };
        segment.frames.clone()
    };
    let perm = if flags & SHM_RDONLY != 0 {
        UserPerm::READ
    } else {
        UserPerm::READ | UserPerm::WRITE
    };
    let space = with_current_process(|proc| proc.space.as_ref().map(SharedSpace::share))
        .flatten()
        .ok_or(Errno::EFAULT)?;
    space.attach_shared(&frames, perm, shmaddr)
}

pub fn shmdt(addr: UserAddr) -> SyscallResult {
    let space = with_current_process(|proc| proc.space.as_ref().map(SharedSpace::share))
        .flatten()
        .ok_or(Errno::EINVAL)?;
    space.detach_shared(addr)
}

pub fn shmctl(shmid: i32, cmd: usize) -> SyscallResult {
    if cmd != SHM_IPC_RMID {
        return Err(Errno::EINVAL);
    }
    let mut table = SHM_TABLE.lock();
    if table.segments.remove(&shmid).is_some() {
        Ok(0)
    } else {
        Err(Errno::EINVAL)
    }
}

pub fn mmap_current(
    addr: UserAddr,
    len: usize,
    prot: usize,
    flags: usize,
    fd: isize,
    offset: usize,
) -> SyscallResult {
    let (space, file_desc) = {
        let mut guard = TASK_MANAGER.lock();
        let state = guard.as_mut().ok_or(Errno::EINVAL)?;
        let current = state.current;
        let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
        let space = proc.space.as_ref().ok_or(Errno::EFAULT)?.share();
        let file_desc = if flags & MAP_ANONYMOUS != 0 {
            None
        } else if fd < 0 {
            return Err(Errno::EBADF);
        } else {
            match proc.fds.get(fd as usize) {
                Some(FileObject::File(desc)) => Some(desc),
                _ => return Err(Errno::EBADF),
            }
        };
        (space, file_desc)
    };
    let file_data = match file_desc {
        Some(desc) => Some(desc.mmap_data()?),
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
    true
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

/// Arms or disarms `ITIMER_REAL` and returns the previous `(interval_us, remaining_us)`.
pub fn set_real_timer(which: i32, new: Option<(u64, u64)>) -> Result<(u64, u64), Errno> {
    if which != 0 {
        return Err(Errno::EINVAL);
    }
    let mut guard = TASK_MANAGER.lock();
    let state = guard.as_mut().ok_or(Errno::EINVAL)?;
    let current = state.current;
    let proc = find_proc_mut(state, current).ok_or(Errno::EINVAL)?;
    let now = ostd::hal::current_time_us();
    let old_interval = proc.alarm_interval_us;
    let old_remaining = if proc.alarm_next_us != 0 {
        proc.alarm_next_us.saturating_sub(now)
    } else {
        0
    };
    if let Some((interval_us, value_us)) = new {
        proc.alarm_interval_us = interval_us;
        proc.alarm_next_us = if value_us != 0 {
            now.saturating_add(value_us)
        } else {
            0
        };
    }
    Ok((old_interval, old_remaining))
}

/// Returns the current `ITIMER_REAL` state as `(interval_us, remaining_us)`.
pub fn get_real_timer(which: i32) -> Result<(u64, u64), Errno> {
    if which != 0 {
        return Err(Errno::EINVAL);
    }
    with_current_process(|proc| {
        let now = ostd::hal::current_time_us();
        let remaining = if proc.alarm_next_us != 0 {
            proc.alarm_next_us.saturating_sub(now)
        } else {
            0
        };
        (proc.alarm_interval_us, remaining)
    })
    .ok_or(Errno::EINVAL)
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
