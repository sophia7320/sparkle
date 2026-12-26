//! LoongArch64 four-level, 4 KiB page-table encoding and operations.

use alloc_crate::sync::Arc;
use alloc_crate::vec::Vec;

use crate::mm::{FrameTracker, MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, UserPerm, VirtAddr};
use crate::sync::RwLock;

use super::{USER_VA_LIMIT, flush_tlb};

const PTE_V: u64 = 1 << 0;
const PTE_D: u64 = 1 << 1;
const PTE_PLVL: u64 = 1 << 2;
const PTE_PLVH: u64 = 1 << 3;
const PTE_MATL: u64 = 1 << 4;
const PTE_NR: u64 = 1 << 61;
const PTE_NX: u64 = 1 << 62;
const PTE_PHYS_MASK: u64 = 0x0000_ffff_ffff_f000;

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
    /// Logical write permission; COW pages keep hardware `PTE_D` clear until resolved.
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

    fn read_pte(&self, entry_index: usize) -> u64 {
        let addr = self.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry_index is within the allocated page-table page.
        unsafe { (addr as *const u64).read_volatile() }
    }
}

impl PageTable {
    pub fn new() -> Option<Self> {
        let root_page = TablePage::new()?;
        let root = RootPageNumber::from_phys(root_page.phys_addr());
        let mut tables = Vec::new();
        tables.try_reserve(1).ok()?;
        tables.push(root_page);
        Some(Self { root, tables })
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
        table.read_pte(entry_index)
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
        let cow = table
            .meta
            .as_ref()
            .is_some_and(|meta_vec| meta_vec[entry_index].cow);
        let value = if cow { value & !PTE_D } else { value };
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
        if let Some(meta_vec) = table.meta.as_mut() {
            meta_vec[entry_index].writable = writable;
        }
    }

    fn ensure_child(&mut self, parent: usize, entry: usize) -> Option<usize> {
        let pte = self.read_entry(parent, entry);
        if pte == 0 {
            if self.tables.try_reserve(1).is_err() {
                return None;
            }
            let child = TablePage::new()?;
            let child_pa = child.phys_addr();
            self.write_entry(parent, entry, (child_pa.as_usize() as u64) & PTE_PHYS_MASK);
            self.tables.push(child);
            return Some(self.tables.len() - 1);
        }
        if pte & !PTE_PHYS_MASK != 0 {
            return None;
        }
        let child_pa = PhysAddr::from_usize((pte & PTE_PHYS_MASK) as usize);
        self.table_index(child_pa)
    }

    fn indices(va: usize) -> (usize, usize, usize, usize) {
        (
            (va >> 39) & 0x1ff,
            (va >> 30) & 0x1ff,
            (va >> 21) & 0x1ff,
            (va >> 12) & 0x1ff,
        )
    }

    fn leaf_location(&self, raw: usize) -> Option<(usize, usize)> {
        let (i3, i2, i1, i0) = Self::indices(raw);
        let pte3 = self.read_entry(0, i3);
        if pte3 == 0 || pte3 & !PTE_PHYS_MASK != 0 {
            return None;
        }
        let table2 = self.table_index(PhysAddr::from_usize((pte3 & PTE_PHYS_MASK) as usize))?;
        let pte2 = self.read_entry(table2, i2);
        if pte2 == 0 || pte2 & !PTE_PHYS_MASK != 0 {
            return None;
        }
        let table1 = self.table_index(PhysAddr::from_usize((pte2 & PTE_PHYS_MASK) as usize))?;
        let pte1 = self.read_entry(table1, i1);
        if pte1 == 0 || pte1 & !PTE_PHYS_MASK != 0 {
            return None;
        }
        let table0 = self.table_index(PhysAddr::from_usize((pte1 & PTE_PHYS_MASK) as usize))?;
        Some((table0, i0))
    }

    fn find_leaf(&self, va: VirtAddr) -> Option<(usize, usize, u64)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let (table0, i0) = self.leaf_location(raw)?;
        let pte0 = self.read_entry(table0, i0);
        if pte0 & PTE_V == 0 {
            return None;
        }
        Some((table0, i0, pte0))
    }

    fn frame_for_va(&self, va: VirtAddr, write: bool) -> Option<(Arc<FrameTracker>, usize)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let (table, entry) = self.leaf_location(raw)?;
        let page_table = &self.tables[table];
        let _guard = page_table.lock.read();
        let pte = page_table.read_pte(entry);
        if pte & PTE_V == 0 {
            return None;
        }
        let user = pte & (PTE_PLVL | PTE_PLVH) == (PTE_PLVL | PTE_PLVH);
        if !user {
            return None;
        }
        if write {
            if pte & PTE_D == 0 {
                return None;
            }
        } else if pte & PTE_NR != 0 {
            return None;
        }
        let meta = page_table.meta.as_ref()?.get(entry)?;
        let frame = meta.frame.as_ref()?.clone();
        Some((frame, raw & (PAGE_SIZE - 1)))
    }

    /// Maps a zeroed user page at `va`. If a user page already exists at
    /// `va`, its permissions are updated. Returns false on conflict or OOM.
    pub fn map_user_page(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        let flags = user_flags(perm);
        if let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) {
            if pte & (PTE_PLVL | PTE_PLVH) != (PTE_PLVL | PTE_PLVH) {
                return false;
            }
            let updated = (pte & PTE_PHYS_MASK) | flags;
            self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
            flush_tlb();
            return true;
        }
        let (i3, i2, i1, i0) = Self::indices(raw);
        let Some(table2) = self.ensure_child(0, i3) else {
            return false;
        };
        let Some(table1) = self.ensure_child(table2, i2) else {
            return false;
        };
        let Some(table0) = self.ensure_child(table1, i1) else {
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
        let pte = ((phys.as_usize() as u64) & PTE_PHYS_MASK) | flags;
        if !self.write_entry_meta(table0, i0, pte, meta) {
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
        let (i3, i2, i1, i0) = Self::indices(raw);
        let Some(table2) = self.ensure_child(0, i3) else {
            return false;
        };
        let Some(table1) = self.ensure_child(table2, i2) else {
            return false;
        };
        let Some(table0) = self.ensure_child(table1, i1) else {
            return false;
        };
        let mut flags = user_flags(perm);
        if cow {
            flags &= !PTE_D;
        }
        let phys = frame.phys_addr();
        let meta = PteMeta {
            frame: Some(frame),
            writable: perm.contains(UserPerm::WRITE),
            cow,
            dirty: false,
        };
        let pte = ((phys.as_usize() as u64) & PTE_PHYS_MASK) | flags;
        self.write_entry_meta(table0, i0, pte, meta)
    }

    fn mark_cow(&mut self, table_index: usize, entry_index: usize, pte: u64, writable: bool) {
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(pte) }
        if let Some(meta_vec) = table.meta.as_mut() {
            meta_vec[entry_index].writable = writable;
            meta_vec[entry_index].cow = true;
        }
    }

    pub fn resolve_cow(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        let Some((table, entry)) = self.leaf_location(raw) else {
            return false;
        };
        let (pte, old_frame) = {
            let page_table = &self.tables[table];
            let _guard = page_table.lock.read();
            let pte = page_table.read_pte(entry);
            if pte & PTE_V == 0 {
                return false;
            }
            if pte & (PTE_PLVL | PTE_PLVH) != (PTE_PLVL | PTE_PLVH) {
                return false;
            }
            let Some(meta) = page_table.meta.as_ref().map(|meta| &meta[entry]) else {
                return false;
            };
            if !meta.cow {
                return pte & PTE_D != 0;
            }
            if !meta.writable {
                return false;
            }
            (pte, meta.frame.clone())
        };
        let Some(old_frame) = old_frame else {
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
        let updated = ((new_phys.as_usize() as u64) & PTE_PHYS_MASK) | flags;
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
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) else {
            return false;
        };
        if pte & (PTE_PLVL | PTE_PLVH) != (PTE_PLVL | PTE_PLVH) {
            return false;
        }
        let updated = (pte & PTE_PHYS_MASK) | user_flags(perm);
        self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
        flush_tlb();
        true
    }

    /// Removes a user mapping at `va`, releasing its backing frame.
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) else {
            return false;
        };
        if pte & (PTE_PLVL | PTE_PLVH) != (PTE_PLVL | PTE_PLVH) {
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
        for i3 in 0..512 {
            let pte3 = self.read_entry(0, i3);
            if pte3 == 0 || pte3 & !PTE_PHYS_MASK != 0 {
                continue;
            }
            let Some(table2) =
                self.table_index(PhysAddr::from_usize((pte3 & PTE_PHYS_MASK) as usize))
            else {
                continue;
            };
            for i2 in 0..512 {
                let pte2 = self.read_entry(table2, i2);
                if pte2 == 0 || pte2 & !PTE_PHYS_MASK != 0 {
                    continue;
                }
                let Some(table1) =
                    self.table_index(PhysAddr::from_usize((pte2 & PTE_PHYS_MASK) as usize))
                else {
                    continue;
                };
                for i1 in 0..512 {
                    let pte1 = self.read_entry(table1, i1);
                    if pte1 == 0 || pte1 & !PTE_PHYS_MASK != 0 {
                        continue;
                    }
                    let Some(table0) =
                        self.table_index(PhysAddr::from_usize((pte1 & PTE_PHYS_MASK) as usize))
                    else {
                        continue;
                    };
                    for i0 in 0..512 {
                        let (pte0, frame, cow, writable) = {
                            let page_table = &self.tables[table0];
                            let _guard = page_table.lock.read();
                            let pte0 = page_table.read_pte(i0);
                            if pte0 & PTE_V == 0
                                || pte0 & (PTE_PLVL | PTE_PLVH) != (PTE_PLVL | PTE_PLVH)
                            {
                                continue;
                            }
                            let Some(meta_vec) = page_table.meta.as_ref() else {
                                continue;
                            };
                            let meta = &meta_vec[i0];
                            let Some(frame) = meta.frame.clone() else {
                                continue;
                            };
                            let writable = meta.writable || pte0 & PTE_D != 0;
                            (pte0, frame, meta.cow || writable, writable)
                        };
                        let va =
                            UserAddr::from_usize((i3 << 39) | (i2 << 30) | (i1 << 21) | (i0 << 12));
                        let mut perm = pte_to_perm(pte0);
                        if writable {
                            perm |= UserPerm::WRITE;
                        } else {
                            perm &= !UserPerm::WRITE;
                        }
                        if cow {
                            if !child.map_shared_page(va, perm, frame, true) {
                                return None;
                            }
                            self.mark_cow(table0, i0, pte0 & !PTE_D, writable);
                        } else if !child.map_shared_page(va, perm, frame, false) {
                            return None;
                        }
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
    if pte & PTE_NR == 0 {
        perm |= UserPerm::READ;
    }
    if pte & PTE_D != 0 {
        perm |= UserPerm::WRITE;
    }
    if pte & PTE_NX == 0 {
        perm |= UserPerm::EXEC;
    }
    perm
}

fn user_flags(perm: UserPerm) -> u64 {
    let mut flags = PTE_V | PTE_PLVL | PTE_PLVH | PTE_MATL;
    if !perm.contains(UserPerm::READ) && !perm.contains(UserPerm::WRITE) {
        flags |= PTE_NR;
    }
    if !perm.contains(UserPerm::EXEC) {
        flags |= PTE_NX;
    }
    if perm.contains(UserPerm::WRITE) {
        flags |= PTE_D;
    }
    flags
}
