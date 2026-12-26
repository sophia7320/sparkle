//! LoongArch64 four-level, 4 KiB page-table encoding and operations.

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
    frame: Option<FrameTracker>,
    writable: bool,
}

/// Descriptor for one page-table page: its frame, per-PTE metadata, and lock.
struct TablePage {
    frame: FrameTracker,
    meta: Vec<PteMeta>,
    lock: RwLock<()>,
}

impl TablePage {
    fn new() -> Option<Self> {
        let frame = FrameTracker::alloc_zeroed(1)?;
        let mut meta = Vec::new();
        meta.try_reserve(512).ok()?;
        meta.resize_with(512, PteMeta::default);
        Some(Self {
            frame,
            meta,
            lock: RwLock::new(()),
        })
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
    ) {
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
        table.meta[entry_index] = meta;
    }

    fn update_entry_perm(
        &mut self,
        table_index: usize,
        entry_index: usize,
        value: u64,
        writable: bool,
    ) {
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
        table.meta[entry_index].writable = writable;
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

    fn find_leaf(&self, va: VirtAddr) -> Option<(usize, usize, u64)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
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
        let pte0 = self.read_entry(table0, i0);
        if pte0 & PTE_V == 0 {
            return None;
        }
        Some((table0, i0, pte0))
    }

    fn translate(&self, va: VirtAddr, write: bool) -> Option<(usize, PhysAddr)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let (table, _entry, pte) = self.find_leaf(va)?;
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
        let pa = PhysAddr::from_usize(((pte & PTE_PHYS_MASK) as usize) | (raw & (PAGE_SIZE - 1)));
        Some((table, pa))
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
            frame: Some(frame),
            writable: perm.contains(UserPerm::WRITE),
        };
        let pte = ((phys.as_usize() as u64) & PTE_PHYS_MASK) | flags;
        self.write_entry_meta(table0, i0, pte, meta);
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
        self.write_entry_meta(table, entry, 0, PteMeta::default());
        flush_tlb();
        true
    }

    /// Creates an independent copy of all user mappings and their contents.
    pub fn fork(&self) -> Option<Self> {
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
                        let pte0 = self.read_entry(table0, i0);
                        if pte0 & PTE_V == 0
                            || pte0 & (PTE_PLVL | PTE_PLVH) != (PTE_PLVL | PTE_PLVH)
                        {
                            continue;
                        }
                        let va =
                            UserAddr::from_usize((i3 << 39) | (i2 << 30) | (i1 << 21) | (i0 << 12));
                        let perm = pte_to_perm(pte0);
                        if !child.map_user_page(va, perm | UserPerm::WRITE) {
                            return None;
                        }
                        let src = PhysAddr::from_usize((pte0 & PTE_PHYS_MASK) as usize);
                        let mut page = [0u8; PAGE_SIZE];
                        let guard = self.tables[table0].lock.read();
                        // SAFETY: source page is mapped and protected by the table-page lock.
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                src.as_usize() as *const u8,
                                page.as_mut_ptr(),
                                PAGE_SIZE,
                            );
                        }
                        drop(guard);
                        if !child.write_user(va, &page) {
                            return None;
                        }
                        if !child.set_user_page_perm(va, perm) {
                            return None;
                        }
                    }
                }
            }
        }
        Some(child)
    }

    /// Translates a user range into page-wise mutable byte slices.
    ///
    /// # Safety
    ///
    /// Caller must ensure no concurrent mutation/unmap and no overlapping
    /// mutable references through another call.
    pub unsafe fn translated_byte_buffer<'a>(
        &'a self,
        addr: UserAddr,
        len: usize,
    ) -> Option<Vec<&'a mut [u8]>> {
        unsafe { translate_byte_buffer_mut(self, addr, len) }
    }

    /// Read-only variant of [`Self::translated_byte_buffer`].
    ///
    /// # Safety
    ///
    /// Caller must ensure range remains mapped and is not concurrently changed.
    pub unsafe fn translated_byte_buffer_ro<'a>(
        &'a self,
        addr: UserAddr,
        len: usize,
    ) -> Option<Vec<&'a [u8]>> {
        unsafe { translate_byte_buffer_ro(self, addr, len) }
    }

    pub fn with_user_write<R>(
        &self,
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
            let (table, pa) = self.translate(VirtAddr::from_usize(start), true)?;
            entries.push((table, pa, chunk));
            start += chunk;
        }
        let mut tables: Vec<usize> = entries.iter().map(|entry| entry.0).collect();
        tables.sort_unstable();
        tables.dedup();
        let _guards: Vec<_> = tables
            .iter()
            .map(|&table| self.tables[table].lock.write())
            .collect();
        let mut buffers = Vec::new();
        buffers.try_reserve(entries.len()).ok()?;
        for (_, pa, chunk) in entries {
            // SAFETY: the corresponding table page lock is held for the duration
            // of the closure.
            let slice = unsafe { core::slice::from_raw_parts_mut(pa.as_usize() as *mut u8, chunk) };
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
            let (table, pa) = self.translate(VirtAddr::from_usize(start), false)?;
            entries.push((table, pa, chunk));
            start += chunk;
        }
        let mut tables: Vec<usize> = entries.iter().map(|entry| entry.0).collect();
        tables.sort_unstable();
        tables.dedup();
        let _guards: Vec<_> = tables
            .iter()
            .map(|&table| self.tables[table].lock.read())
            .collect();
        let mut buffers = Vec::new();
        buffers.try_reserve(entries.len()).ok()?;
        for (_, pa, chunk) in entries {
            // SAFETY: the corresponding table page lock is held for the duration
            // of the closure.
            let slice = unsafe { core::slice::from_raw_parts(pa.as_usize() as *const u8, chunk) };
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

unsafe fn translate_byte_buffer_mut<'a>(
    space: &PageTable,
    addr: UserAddr,
    len: usize,
) -> Option<Vec<&'a mut [u8]>> {
    let addr = addr.as_usize();
    if len == 0 {
        return Some(Vec::new());
    }
    let end = addr.checked_add(len)?;
    if end > USER_VA_LIMIT {
        return None;
    }
    let first_page = addr & !(PAGE_SIZE - 1);
    let pages = (end - first_page).div_ceil(PAGE_SIZE);
    let mut buffers = Vec::new();
    buffers.try_reserve(pages).ok()?;
    let mut start = addr;
    while start < end {
        let page_off = start & (PAGE_SIZE - 1);
        let chunk = (end - start).min(PAGE_SIZE - page_off);
        let (_, pa) = space.translate(VirtAddr::from_usize(start), true)?;
        // SAFETY: caller guarantees exclusive access for this user range.
        let slice = unsafe { core::slice::from_raw_parts_mut(pa.as_usize() as *mut u8, chunk) };
        buffers.push(slice);
        start += chunk;
    }
    Some(buffers)
}

unsafe fn translate_byte_buffer_ro<'a>(
    space: &PageTable,
    addr: UserAddr,
    len: usize,
) -> Option<Vec<&'a [u8]>> {
    let addr = addr.as_usize();
    if len == 0 {
        return Some(Vec::new());
    }
    let end = addr.checked_add(len)?;
    if end > USER_VA_LIMIT {
        return None;
    }
    let first_page = addr & !(PAGE_SIZE - 1);
    let pages = (end - first_page).div_ceil(PAGE_SIZE);
    let mut buffers = Vec::new();
    buffers.try_reserve(pages).ok()?;
    let mut start = addr;
    while start < end {
        let page_off = start & (PAGE_SIZE - 1);
        let chunk = (end - start).min(PAGE_SIZE - page_off);
        let (_, pa) = space.translate(VirtAddr::from_usize(start), false)?;
        // SAFETY: caller guarantees the range stays mapped and unchanged.
        let slice = unsafe { core::slice::from_raw_parts(pa.as_usize() as *const u8, chunk) };
        buffers.push(slice);
        start += chunk;
    }
    Some(buffers)
}
