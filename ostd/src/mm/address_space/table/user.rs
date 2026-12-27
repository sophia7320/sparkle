use alloc_crate::vec::Vec;

use crate::hal::USER_VA_LIMIT;
use crate::mm::frame_lock;
use crate::mm::{MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, VirtAddr};

use super::AddressSpace;

impl AddressSpace {
    pub fn with_user_write<R>(
        &mut self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R> {
        let addr_usize = addr.as_usize();
        if len == 0 {
            let mut empty = [];
            return Some(f(&mut empty));
        }
        let end = addr_usize.checked_add(len)?;
        if end > USER_VA_LIMIT {
            return None;
        }
        let mut entries = Vec::new();
        let pages = (end - (addr_usize & !(PAGE_SIZE - 1))).div_ceil(PAGE_SIZE);
        if pages == 1 {
            let va = UserAddr::from_usize(addr_usize);
            if !self.resolve_cow(va) {
                return None;
            }
            let (frame, offset) = self.frame_for_va(VirtAddr::from_usize(addr_usize), true)?;
            let pfn_addr = PhysAddr::from_usize(frame.pfn() * PAGE_SIZE);
            let guard = frame_lock::lock_for(pfn_addr).map(|lock| lock.write())?;
            let ptr = frame.phys_addr().add(offset).as_usize() as *mut u8;
            // SAFETY: the content-frame write lock and frame Arc are held for
            // the duration of the closure.
            let slice = unsafe { core::slice::from_raw_parts_mut(ptr, len) };
            let mut buffers = [slice];
            let result = f(&mut buffers);
            drop(guard);
            return Some(result);
        }
        entries.try_reserve(pages).ok()?;
        let mut start = addr_usize;
        while start < end {
            let page_off = start & (PAGE_SIZE - 1);
            let chunk = (end - start).min(PAGE_SIZE - page_off);
            if !self.resolve_cow(UserAddr::from_usize(start)) {
                return None;
            }
            let (frame, offset) = self.frame_for_va(VirtAddr::from_usize(start), true)?;
            entries.push((frame, offset, chunk));
            start += chunk;
        }
        let mut pfns: Vec<usize> = entries.iter().map(|entry| entry.0.pfn()).collect();
        pfns.sort_unstable();
        pfns.dedup();
        if pfns.len() != entries.len() {
            return None;
        }
        let _guards: Vec<_> = pfns
            .iter()
            .map(|&pfn| {
                frame_lock::lock_for(PhysAddr::from_usize(pfn * PAGE_SIZE)).map(|lock| lock.write())
            })
            .collect::<Option<Vec<_>>>()?;
        let mut buffers = Vec::new();
        buffers.try_reserve(entries.len()).ok()?;
        for (frame, offset, chunk) in &entries {
            let addr = frame.phys_addr().add(*offset).as_usize();
            // SAFETY: distinct content-frame write locks and frame Arcs are held
            // for the duration of the closure.
            let slice = unsafe { core::slice::from_raw_parts_mut(addr as *mut u8, *chunk) };
            buffers.push(slice);
        }
        Some(f(&mut buffers))
    }

    pub fn with_user_read<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&[&[u8]]) -> R,
    ) -> Option<R> {
        let addr_usize = addr.as_usize();
        if len == 0 {
            let empty: [&[u8]; 0] = [];
            return Some(f(&empty));
        }
        let end = addr_usize.checked_add(len)?;
        if end > USER_VA_LIMIT {
            return None;
        }
        let mut entries = Vec::new();
        let pages = (end - (addr_usize & !(PAGE_SIZE - 1))).div_ceil(PAGE_SIZE);
        if pages == 1 {
            let (frame, offset) = self.frame_for_va(VirtAddr::from_usize(addr_usize), false)?;
            let pfn_addr = PhysAddr::from_usize(frame.pfn() * PAGE_SIZE);
            let guard = frame_lock::lock_for(pfn_addr).map(|lock| lock.read())?;
            let ptr = frame.phys_addr().add(offset).as_usize() as *const u8;
            // SAFETY: the content-frame read lock and frame Arc are held for
            // the duration of the closure.
            let slice = unsafe { core::slice::from_raw_parts(ptr, len) };
            let buffers = [slice];
            let result = f(&buffers);
            drop(guard);
            return Some(result);
        }
        entries.try_reserve(pages).ok()?;
        let mut start = addr_usize;
        while start < end {
            let page_off = start & (PAGE_SIZE - 1);
            let chunk = (end - start).min(PAGE_SIZE - page_off);
            let (frame, offset) = self.frame_for_va(VirtAddr::from_usize(start), false)?;
            entries.push((frame, offset, chunk));
            start += chunk;
        }
        let mut pfns: Vec<usize> = entries.iter().map(|entry| entry.0.pfn()).collect();
        pfns.sort_unstable();
        pfns.dedup();
        let _guards: Vec<_> = pfns
            .iter()
            .map(|&pfn| {
                frame_lock::lock_for(PhysAddr::from_usize(pfn * PAGE_SIZE)).map(|lock| lock.read())
            })
            .collect::<Option<Vec<_>>>()?;
        let mut buffers = Vec::new();
        buffers.try_reserve(entries.len()).ok()?;
        for (frame, offset, chunk) in &entries {
            let addr = frame.phys_addr().add(*offset).as_usize();
            // SAFETY: content-frame read locks and frame Arcs are held for the
            // duration of the closure.
            let slice = unsafe { core::slice::from_raw_parts(addr as *const u8, *chunk) };
            buffers.push(slice);
        }
        Some(f(&buffers))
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

    pub fn write_user(&mut self, addr: UserAddr, data: &[u8]) -> bool {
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
}
