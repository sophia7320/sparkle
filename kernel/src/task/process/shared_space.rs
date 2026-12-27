//! Shared address-space handle and user memory access methods.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use ostd::hal::{USER_STACK_PAGES, USER_STACK_TOP};
use ostd::mm::{AddressSpace, FrameTracker, MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, UserPerm};
use ostd::sync::Mutex;

use crate::syscall::{Errno, SyscallResult};
use crate::task::elf::USER_STACK_EAGER_PAGES;

use super::mmap::{MAP_FIXED, MAP_NORESERVE, MAX_SINGLE_ALLOC_BYTES};
use super::vma::{
    LazyVma, MmState, align_up_page, allocate_mmap_addr, overlaps_kernel_identity,
    unmap_mapped_pages,
};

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

    pub(super) fn brk(&self, addr: UserAddr) -> Result<UserAddr, Errno> {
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

    pub(super) fn mmap(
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

    pub(super) fn attach_shared(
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

    pub(super) fn detach_shared(&self, addr: UserAddr) -> SyscallResult {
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

    pub(super) fn munmap(&self, addr: UserAddr, len: usize) -> SyscallResult {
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

    pub(super) fn mprotect(&self, addr: UserAddr, len: usize, perm: UserPerm) -> SyscallResult {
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
