//! riscv64 Sv39 page-table encoding and hardware page-table operations.

use alloc_crate::sync::Arc;
use alloc_crate::vec::Vec;

use crate::mm::{FrameTracker, MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, UserPerm, VirtAddr};
use crate::sync::RwLock;

use super::{USER_VA_LIMIT, flush_tlb, kernel_identity_range, mmio_identity_range};

pub(crate) const PTE_V: u64 = 1 << 0;
pub(crate) const PTE_R: u64 = 1 << 1;
pub(crate) const PTE_W: u64 = 1 << 2;
pub(crate) const PTE_X: u64 = 1 << 3;
pub(crate) const PTE_U: u64 = 1 << 4;
pub(crate) const PTE_A: u64 = 1 << 6;
pub(crate) const PTE_D: u64 = 1 << 7;
pub(crate) const PTE_FLAGS: u64 = PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D;

pub(crate) const SATP_MODE_SV39: usize = 8;

/// Physical page number of a page table's root page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootPageNumber(usize);

impl RootPageNumber {
    pub const fn from_phys(phys_addr: PhysAddr) -> Self {
        Self(phys_addr.as_usize() / PAGE_SIZE)
    }

    pub const fn pfn(self) -> usize {
        self.0
    }

    pub const fn phys_addr(self) -> PhysAddr {
        PhysAddr::from_usize(self.0 * PAGE_SIZE)
    }
}

/// Page-table abstraction owning the root and all descendant table pages.
pub struct PageTable {
    root: RootPageNumber,
    tables: Vec<TablePage>,
}

/// Per-PTE metadata owned by a page-table page descriptor.
#[derive(Default)]
#[allow(dead_code)]
struct PteMeta {
    frame: Option<Arc<FrameTracker>>,
    writable: bool,
    cow: bool,
    dirty: bool,
}

/// Descriptor for one page-table page: its frame, per-PTE metadata, and lock.
struct TablePage {
    frame: FrameTracker,
    meta: Option<Vec<PteMeta>>,
    lock: RwLock<()>,
}

impl TablePage {
    fn new() -> Option<Self> {
        let frame = FrameTracker::alloc_zeroed(1)?;
        Some(Self {
            frame,
            meta: None,
            lock: RwLock::new(()),
        })
    }

    fn ensure_meta(&mut self) -> bool {
        if self.meta.is_some() {
            return true;
        }
        let mut meta = Vec::new();
        if meta.try_reserve(512).is_err() {
            return false;
        }
        meta.resize_with(512, PteMeta::default);
        self.meta = Some(meta);
        true
    }

    fn phys_addr(&self) -> PhysAddr {
        self.frame.phys_addr()
    }
}

impl PageTable {
    pub fn new() -> Option<Self> {
        let root_page = TablePage::new()?;
        let root = RootPageNumber::from_phys(root_page.phys_addr());
        let mut tables = Vec::new();
        tables.try_reserve(1).ok()?;
        tables.push(root_page);
        let mut table = Self { root, tables };
        if !table.map_kernel_identity() {
            return None;
        }
        Some(table)
    }

    pub fn root_number(&self) -> RootPageNumber {
        self.root
    }

    pub(crate) fn root_phys_addr(&self) -> PhysAddr {
        self.root.phys_addr()
    }

    fn table_index(&self, phys_addr: PhysAddr) -> Option<usize> {
        self.tables
            .iter()
            .position(|table| table.phys_addr() == phys_addr)
    }

    fn read_entry(&self, table_index: usize, entry_index: usize) -> u64 {
        let table = &self.tables[table_index];
        let _guard = table.lock.read();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *const u64).read_volatile() }
    }

    fn write_entry(&mut self, table_index: usize, entry_index: usize, value: u64) {
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
    }

    fn write_entry_meta(
        &mut self,
        table_index: usize,
        entry_index: usize,
        value: u64,
        meta: PteMeta,
    ) -> bool {
        if !self.tables[table_index].ensure_meta() {
            return false;
        }
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
        if let Some(meta_vec) = table.meta.as_mut() {
            meta_vec[entry_index] = meta;
        }
        true
    }

    fn update_entry_perm(
        &mut self,
        table_index: usize,
        entry_index: usize,
        value: u64,
        writable: bool,
    ) {
        if !self.tables[table_index].ensure_meta() {
            return;
        }
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
        if let Some(meta_vec) = table.meta.as_mut() {
            meta_vec[entry_index].writable = writable;
        }
    }

    fn ensure_child(&mut self, parent: usize, entry: usize) -> Option<usize> {
        let pte = self.read_entry(parent, entry);
        if pte & PTE_V == 0 {
            if self.tables.try_reserve(1).is_err() {
                return None;
            }
            let child = TablePage::new()?;
            let child_pa = child.phys_addr();
            self.write_entry(
                parent,
                entry,
                ((child_pa.as_usize() as u64) >> 12) << 10 | PTE_V,
            );
            self.tables.push(child);
            return Some(self.tables.len() - 1);
        }
        if pte & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        self.table_index(pte_phys(pte)?)
    }

    fn map_kernel_identity(&mut self) -> bool {
        let (ram_start, ram_end) = kernel_identity_range();
        let mut addr = ram_start.as_usize();
        let ram_end = ram_end.as_usize();
        while addr < ram_end {
            let vpn2 = (addr >> 30) & 0x1ff;
            let vpn1 = (addr >> 21) & 0x1ff;
            let Some(table1) = self.ensure_child(0, vpn2) else {
                return false;
            };
            if self.read_entry(table1, vpn1) & PTE_V != 0 {
                return false;
            }
            let pte = ((addr as u64) >> 12) << 10 | PTE_FLAGS;
            self.write_entry(table1, vpn1, pte);
            addr += 2 * 1024 * 1024;
        }
        let (mmio_start, mmio_end) = mmio_identity_range();
        let mut addr = mmio_start.as_usize();
        let mmio_end = mmio_end.as_usize();
        while addr < mmio_end {
            let vpn2 = (addr >> 30) & 0x1ff;
            let vpn1 = (addr >> 21) & 0x1ff;
            let vpn0 = (addr >> 12) & 0x1ff;
            let Some(table1) = self.ensure_child(0, vpn2) else {
                return false;
            };
            let Some(table0) = self.ensure_child(table1, vpn1) else {
                return false;
            };
            if self.read_entry(table0, vpn0) & PTE_V != 0 {
                return false;
            }
            let pte = ((addr as u64) >> 12) << 10 | PTE_FLAGS;
            self.write_entry(table0, vpn0, pte);
            addr += PAGE_SIZE;
        }
        true
    }

    fn find_leaf(&self, va: VirtAddr) -> Option<(usize, usize, u64)> {
        let va = va.as_usize();
        let vpn2 = (va >> 30) & 0x1ff;
        let vpn1 = (va >> 21) & 0x1ff;
        let vpn0 = (va >> 12) & 0x1ff;
        let pte2 = self.read_entry(0, vpn2);
        if pte2 & PTE_V == 0 || pte2 & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        let table1 = self.table_index(pte_phys(pte2)?)?;
        let pte1 = self.read_entry(table1, vpn1);
        if pte1 & PTE_V == 0 || pte1 & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        let table0 = self.table_index(pte_phys(pte1)?)?;
        let pte0 = self.read_entry(table0, vpn0);
        if pte0 & PTE_V == 0 {
            return None;
        }
        Some((table0, vpn0, pte0))
    }

    fn frame_for_va(&self, va: VirtAddr, write: bool) -> Option<(Arc<FrameTracker>, usize)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let need = if write { PTE_W } else { PTE_R };
        let vpn2 = (raw >> 30) & 0x1ff;
        let vpn1 = (raw >> 21) & 0x1ff;
        let vpn0 = (raw >> 12) & 0x1ff;
        let pte2 = self.read_entry(0, vpn2);
        if pte2 & PTE_V == 0 || pte2 & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        let table1 = self.table_index(pte_phys(pte2)?)?;
        let pte1 = self.read_entry(table1, vpn1);
        if pte1 & PTE_V == 0 || pte1 & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        let table0 = self.table_index(pte_phys(pte1)?)?;
        let pte0 = self.read_entry(table0, vpn0);
        if pte0 & PTE_V == 0 || pte0 & PTE_U == 0 || pte0 & need == 0 {
            return None;
        }
        let page_table = &self.tables[table0];
        let _guard = page_table.lock.read();
        let meta = page_table.meta.as_ref()?.get(vpn0)?;
        let frame = meta.frame.as_ref()?.clone();
        Some((frame, raw & (PAGE_SIZE - 1)))
    }

    /// Maps a zeroed user page at `va`. If a user page already exists at
    /// `va`, its permissions are extended. Returns false on conflict or OOM.
    pub fn map_user_page(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        let flags = user_flags(perm);
        if let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) {
            if pte & PTE_U == 0 {
                return false;
            }
            let updated = (pte & !(PTE_R | PTE_W | PTE_X)) | flags;
            self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
            flush_tlb();
            return true;
        }
        let vpn2 = (raw >> 30) & 0x1ff;
        let vpn1 = (raw >> 21) & 0x1ff;
        let vpn0 = (raw >> 12) & 0x1ff;
        let Some(table1) = self.ensure_child(0, vpn2) else {
            return false;
        };
        let Some(table0) = self.ensure_child(table1, vpn1) else {
            return false;
        };
        let Some(frame) = FrameTracker::alloc_zeroed(1) else {
            return false;
        };
        let phys = frame.phys_addr();
        let meta = PteMeta {
            frame: Some(Arc::new(frame)),
            writable: perm.contains(UserPerm::WRITE),
            cow: false,
            dirty: false,
        };
        let pte = ((phys.as_usize() as u64) >> 12) << 10 | flags;
        if !self.write_entry_meta(table0, vpn0, pte, meta) {
            return false;
        }
        flush_tlb();
        true
    }

    fn map_shared_page(
        &mut self,
        va: UserAddr,
        perm: UserPerm,
        frame: Arc<FrameTracker>,
        cow: bool,
    ) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT || self.find_leaf(VirtAddr::from_usize(raw)).is_some() {
            return false;
        }
        let vpn2 = (raw >> 30) & 0x1ff;
        let vpn1 = (raw >> 21) & 0x1ff;
        let vpn0 = (raw >> 12) & 0x1ff;
        let Some(table1) = self.ensure_child(0, vpn2) else {
            return false;
        };
        let Some(table0) = self.ensure_child(table1, vpn1) else {
            return false;
        };
        let mut flags = user_flags(perm);
        if cow {
            flags &= !PTE_W;
        }
        let phys = frame.phys_addr();
        let meta = PteMeta {
            frame: Some(frame),
            writable: !cow && perm.contains(UserPerm::WRITE),
            cow,
            dirty: false,
        };
        let pte = ((phys.as_usize() as u64) >> 12) << 10 | flags;
        self.write_entry_meta(table0, vpn0, pte, meta)
    }

    fn mark_cow(&mut self, table_index: usize, entry_index: usize, pte: u64) {
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(pte) }
        if let Some(meta_vec) = table.meta.as_mut() {
            meta_vec[entry_index].writable = false;
            meta_vec[entry_index].cow = true;
        }
    }

    pub fn resolve_cow(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if pte & PTE_U == 0 {
            return false;
        }
        let Some(old_frame) = ({
            let page_table = &self.tables[table];
            let _guard = page_table.lock.read();
            let Some(meta) = page_table.meta.as_ref().map(|meta| &meta[entry]) else {
                return false;
            };
            if !meta.cow {
                return pte & PTE_W != 0;
            }
            meta.frame.clone()
        }) else {
            return false;
        };
        let Some(new_frame) = FrameTracker::alloc_zeroed(1) else {
            return false;
        };
        let old_phys = old_frame.phys_addr();
        let new_phys = new_frame.phys_addr();
        // SAFETY: the old frame is read-only while COW-shared, and the new
        // frame is private and not yet published.
        unsafe {
            core::ptr::copy_nonoverlapping(
                old_phys.as_usize() as *const u8,
                new_phys.as_usize() as *mut u8,
                PAGE_SIZE,
            );
        }
        let perm = pte_to_perm(pte) | UserPerm::WRITE;
        let flags = user_flags(perm);
        let updated = ((new_phys.as_usize() as u64) >> 12) << 10 | flags;
        let meta = PteMeta {
            frame: Some(Arc::new(new_frame)),
            writable: true,
            cow: false,
            dirty: true,
        };
        if !self.write_entry_meta(table, entry, updated, meta) {
            return false;
        }
        flush_tlb();
        true
    }

    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if pte & PTE_U == 0 {
            return false;
        }
        let updated = (pte & !(PTE_R | PTE_W | PTE_X)) | user_flags(perm);
        self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
        flush_tlb();
        true
    }

    /// Removes a user mapping at `va`, releasing its backing frame.
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        if va.as_usize() >= USER_VA_LIMIT {
            return false;
        }
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if pte & PTE_U == 0 {
            return false;
        }
        if !self.write_entry_meta(table, entry, 0, PteMeta::default()) {
            return false;
        }
        flush_tlb();
        true
    }

    /// Creates a copy-on-write child address space.
    pub fn fork(&mut self) -> Option<Self> {
        let mut child = Self::new()?;
        for vpn2 in 0..512 {
            let pte2 = self.read_entry(0, vpn2);
            if pte2 & PTE_V == 0 || pte2 & (PTE_R | PTE_W | PTE_X) != 0 {
                continue;
            }
            let Some(table1) = self.table_index(pte_phys(pte2)?) else {
                continue;
            };
            for vpn1 in 0..512 {
                let pte1 = self.read_entry(table1, vpn1);
                if pte1 & PTE_V == 0 || pte1 & (PTE_R | PTE_W | PTE_X) != 0 {
                    continue;
                }
                let Some(table0) = self.table_index(pte_phys(pte1)?) else {
                    continue;
                };
                for vpn0 in 0..512 {
                    let pte0 = self.read_entry(table0, vpn0);
                    if pte0 & PTE_V == 0 || pte0 & PTE_U == 0 {
                        continue;
                    }
                    let (frame, cow) = {
                        let page_table = &self.tables[table0];
                        let _guard = page_table.lock.read();
                        let Some(meta_vec) = page_table.meta.as_ref() else {
                            continue;
                        };
                        let meta = &meta_vec[vpn0];
                        (
                            meta.frame.clone(),
                            meta.cow || meta.writable || pte0 & PTE_W != 0,
                        )
                    };
                    let Some(frame) = frame else {
                        continue;
                    };
                    let va = UserAddr::from_usize((vpn2 << 30) | (vpn1 << 21) | (vpn0 << 12));
                    let perm = pte_to_perm(pte0);
                    if cow {
                        if !child.map_shared_page(va, perm & !UserPerm::WRITE, frame.clone(), true)
                        {
                            return None;
                        }
                        self.mark_cow(table0, vpn0, pte0 & !PTE_W);
                    } else if !child.map_shared_page(va, perm, frame, false) {
                        return None;
                    }
                }
            }
        }
        flush_tlb();
        Some(child)
    }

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
                crate::mm::frame_lock::lock_for(PhysAddr::from_usize(pfn * PAGE_SIZE))
                    .map(|lock| lock.write())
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
                crate::mm::frame_lock::lock_for(PhysAddr::from_usize(pfn * PAGE_SIZE))
                    .map(|lock| lock.read())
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

fn pte_to_perm(pte: u64) -> UserPerm {
    let mut perm = UserPerm::empty();
    if pte & PTE_R != 0 {
        perm |= UserPerm::READ;
    }
    if pte & PTE_W != 0 {
        perm |= UserPerm::WRITE;
    }
    if pte & PTE_X != 0 {
        perm |= UserPerm::EXEC;
    }
    perm
}

fn pte_phys(pte: u64) -> Option<PhysAddr> {
    let pa = (((pte >> 10) & 0x0000_0fff_ffff_ffff) as usize) << 12;
    if pa == 0 {
        None
    } else {
        Some(PhysAddr::from_usize(pa))
    }
}

fn user_flags(perm: UserPerm) -> u64 {
    let mut flags = PTE_V | PTE_U | PTE_A | PTE_D;
    if perm.contains(UserPerm::READ) {
        flags |= PTE_R;
    }
    if perm.contains(UserPerm::WRITE) {
        flags |= PTE_R | PTE_W;
    }
    if perm.contains(UserPerm::EXEC) {
        flags |= PTE_X;
    }
    flags
}
