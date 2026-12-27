//! Architecture-neutral address-space traversal, COW, and user-memory access.

use alloc_crate::sync::Arc;
use alloc_crate::vec::Vec;

use crate::hal::paging::Arch as ActivePaging;
use crate::hal::{USER_VA_LIMIT, flush_tlb, switch_root};
use crate::mm::frame_lock;
use crate::mm::{
    FrameTracker, MemoryAddr, PAGE_SIZE, PagingArch, PhysAddr, UserAddr, UserPerm, VirtAddr,
};
use crate::sync::RwLock;

const INDEX_BITS: usize = 9;
const ENTRIES_PER_TABLE: usize = 1 << INDEX_BITS;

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

/// Per-PTE metadata owned by a page-table page descriptor.
#[derive(Default)]
#[allow(dead_code)]
struct PteMeta {
    frame: Option<Arc<FrameTracker>>,
    writable: bool,
    cow: bool,
    shared: bool,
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
        if meta.try_reserve(ENTRIES_PER_TABLE).is_err() {
            return false;
        }
        meta.resize_with(ENTRIES_PER_TABLE, PteMeta::default);
        self.meta = Some(meta);
        true
    }

    fn phys_addr(&self) -> PhysAddr {
        self.frame.phys_addr()
    }

    fn read_pte(&self, entry_index: usize) -> u64 {
        Self::read_pte_at(self.phys_addr(), entry_index)
    }

    fn read_pte_at(phys: PhysAddr, entry_index: usize) -> u64 {
        let addr = phys.add(entry_index * 8).as_usize();
        // SAFETY: entry_index is within the allocated page-table page.
        unsafe { (addr as *const u64).read_volatile() }
    }

    fn write_pte_at(phys: PhysAddr, entry_index: usize, value: u64) {
        let addr = phys.add(entry_index * 8).as_usize();
        // SAFETY: entry_index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
    }
}

/// Address space owning the root page-table frame number and all table pages.
pub struct AddressSpace {
    root: RootPageNumber,
    tables: Vec<TablePage>,
}

/// Page-table abstraction aliasing [`AddressSpace`].
pub type PageTable = AddressSpace;

impl AddressSpace {
    fn index(raw: usize, level: usize) -> usize {
        (raw >> (12 + INDEX_BITS * level)) & (ENTRIES_PER_TABLE - 1)
    }

    pub fn new() -> Option<Self> {
        if !ActivePaging::SUPPORTED {
            return None;
        }
        let root_page = TablePage::new()?;
        let root = RootPageNumber::from_phys(root_page.phys_addr());
        let mut tables = Vec::new();
        tables.try_reserve(1).ok()?;
        tables.push(root_page);
        let mut space = Self { root, tables };
        if !ActivePaging::map_kernel(&mut space) {
            return None;
        }
        Some(space)
    }

    pub fn root_number(&self) -> RootPageNumber {
        self.root
    }

    pub fn root_phys_addr(&self) -> PhysAddr {
        self.root.phys_addr()
    }

    fn table_index(&self, phys_addr: PhysAddr) -> Option<usize> {
        self.tables
            .iter()
            .position(|table| table.phys_addr() == phys_addr)
    }

    pub(crate) fn read_entry(&self, table_index: usize, entry_index: usize) -> u64 {
        let table = &self.tables[table_index];
        let _guard = table.lock.read();
        table.read_pte(entry_index)
    }

    pub(crate) fn write_entry(&mut self, table_index: usize, entry_index: usize, value: u64) {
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
        let value = if cow {
            ActivePaging::clear_write(value)
        } else {
            value
        };
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
        // SAFETY: entry index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
        if let Some(meta_vec) = table.meta.as_mut() {
            meta_vec[entry_index].writable = writable;
        }
    }

    pub(crate) fn ensure_child(&mut self, parent: usize, entry: usize) -> Option<usize> {
        let pte = self.read_entry(parent, entry);
        if pte == 0 {
            if self.tables.try_reserve(1).is_err() {
                return None;
            }
            let child = TablePage::new()?;
            let child_pa = child.phys_addr();
            self.write_entry(parent, entry, ActivePaging::encode_table(child_pa));
            self.tables.push(child);
            return Some(self.tables.len() - 1);
        }
        if !ActivePaging::is_table(pte) {
            return None;
        }
        self.table_index(ActivePaging::table_phys(pte)?)
    }

    fn ensure_leaf_table(&mut self, raw: usize) -> Option<usize> {
        let mut table = 0;
        for level in (1..ActivePaging::LEVELS).rev() {
            table = self.ensure_child(table, Self::index(raw, level))?;
        }
        Some(table)
    }

    fn leaf_location(&self, raw: usize) -> Option<(usize, usize)> {
        let mut table = 0;
        for level in (1..ActivePaging::LEVELS).rev() {
            let pte = self.read_entry(table, Self::index(raw, level));
            if !ActivePaging::is_table(pte) {
                return None;
            }
            table = self.table_index(ActivePaging::table_phys(pte)?)?;
        }
        Some((table, Self::index(raw, 0)))
    }

    fn find_leaf(&self, va: VirtAddr) -> Option<(usize, usize, u64)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let (table, entry) = self.leaf_location(raw)?;
        let pte = self.read_entry(table, entry);
        if !ActivePaging::is_valid(pte) {
            return None;
        }
        Some((table, entry, pte))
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
        if !ActivePaging::is_valid(pte) || !ActivePaging::is_user(pte) {
            return None;
        }
        let need = if write {
            UserPerm::WRITE
        } else {
            UserPerm::READ
        };
        if !ActivePaging::pte_perm(pte).contains(need) {
            return None;
        }
        let meta = page_table.meta.as_ref()?.get(entry)?;
        let frame = meta.frame.as_ref()?.clone();
        Some((frame, raw & (PAGE_SIZE - 1)))
    }

    /// Maps a zeroed user page at `va`. If a user page already exists at
    /// `va`, its permissions are updated. Returns false on conflict or OOM.
    pub fn map_user_page(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.map_user_page_inner(va, perm, true)
    }

    /// Maps a zeroed user page without flushing the TLB. The caller must
    /// flush or switch to this address space before user access.
    pub fn map_user_page_no_flush(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.map_user_page_inner(va, perm, false)
    }

    fn map_user_page_inner(&mut self, va: UserAddr, perm: UserPerm, flush: bool) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        if let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) {
            if !ActivePaging::is_user(pte) {
                return false;
            }
            let updated = ActivePaging::replace_perm(pte, perm);
            self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
            if flush {
                flush_tlb();
            }
            return true;
        }
        let Some(table0) = self.ensure_leaf_table(raw) else {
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
            shared: false,
            dirty: false,
        };
        let pte = ActivePaging::encode_leaf(phys, perm);
        if !self.write_entry_meta(table0, Self::index(raw, 0), pte, meta) {
            return false;
        }
        if flush {
            flush_tlb();
        }
        true
    }

    /// Maps an already allocated frame as a true shared mapping.
    ///
    /// The frame stays writable in every process that maps or forks this address
    /// space; no copy-on-write break is performed. Returns false on overlap or
    /// page-table allocation failure.
    pub fn map_shared_frame(
        &mut self,
        va: UserAddr,
        perm: UserPerm,
        frame: Arc<FrameTracker>,
    ) -> bool {
        self.map_shared_page(va, perm, frame, false, true)
    }

    fn map_shared_page(
        &mut self,
        va: UserAddr,
        perm: UserPerm,
        frame: Arc<FrameTracker>,
        cow: bool,
        shared: bool,
    ) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT || self.find_leaf(VirtAddr::from_usize(raw)).is_some() {
            return false;
        }
        let Some(table0) = self.ensure_leaf_table(raw) else {
            return false;
        };
        let phys = frame.phys_addr();
        let meta = PteMeta {
            frame: Some(frame),
            writable: perm.contains(UserPerm::WRITE),
            cow,
            shared,
            dirty: false,
        };
        let mut pte = ActivePaging::encode_leaf(phys, perm);
        if cow {
            pte = ActivePaging::clear_write(pte);
        }
        self.write_entry_meta(table0, Self::index(raw, 0), pte, meta)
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
            if !ActivePaging::is_valid(pte) || !ActivePaging::is_user(pte) {
                return false;
            }
            let Some(meta) = page_table.meta.as_ref().map(|meta| &meta[entry]) else {
                return false;
            };
            if !meta.writable {
                return false;
            }
            if !meta.cow {
                return ActivePaging::pte_perm(pte).contains(UserPerm::WRITE);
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
        let perm = ActivePaging::pte_perm(pte) | UserPerm::WRITE;
        let updated = ActivePaging::encode_leaf(new_phys, perm);
        let meta = PteMeta {
            frame: Some(Arc::new(new_frame)),
            writable: true,
            cow: false,
            shared: false,
            dirty: true,
        };
        if !self.write_entry_meta(table, entry, updated, meta) {
            return false;
        }
        flush_tlb();
        true
    }

    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.set_user_page_perm_inner(va, perm, true)
    }

    /// Updates a user page's permissions without flushing the TLB. The caller
    /// must flush or switch to this address space before user access.
    pub fn set_user_page_perm_no_flush(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.set_user_page_perm_inner(va, perm, false)
    }

    fn set_user_page_perm_inner(&mut self, va: UserAddr, perm: UserPerm, flush: bool) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if !ActivePaging::is_user(pte) {
            return false;
        }
        let updated = ActivePaging::replace_perm(pte, perm);
        self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
        if flush {
            flush_tlb();
        }
        true
    }

    /// Removes a user mapping at `va`, releasing its backing frame.
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if !ActivePaging::is_user(pte) {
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
        self.fork_table(&mut child, 0, 0, ActivePaging::LEVELS - 1)?;
        flush_tlb();
        Some(child)
    }

    fn fork_table(
        &mut self,
        child: &mut Self,
        table: usize,
        child_table: usize,
        level: usize,
    ) -> Option<()> {
        if level == 0 {
            return self.fork_leaf_table(child, table, child_table);
        }
        for entry in 0..ENTRIES_PER_TABLE {
            let pte = self.read_entry(table, entry);
            if !ActivePaging::is_table(pte) {
                continue;
            }
            let Some(phys) = ActivePaging::table_phys(pte) else {
                continue;
            };
            let Some(next_table) = self.table_index(phys) else {
                continue;
            };
            let child_next = child.ensure_child(child_table, entry)?;
            self.fork_table(child, next_table, child_next, level - 1)?;
        }
        Some(())
    }

    fn fork_leaf_table(
        &mut self,
        child: &mut Self,
        table: usize,
        child_table: usize,
    ) -> Option<()> {
        if self.tables[table].meta.is_none() {
            return Some(());
        }
        if !child.tables[child_table].ensure_meta() {
            return None;
        }
        let parent_phys = self.tables[table].phys_addr();
        let child_phys = child.tables[child_table].phys_addr();
        let parent_page = &mut self.tables[table];
        let child_page = &mut child.tables[child_table];
        let _parent_guard = parent_page.lock.write();
        let _child_guard = child_page.lock.write();
        let Some(parent_meta) = parent_page.meta.as_mut() else {
            return Some(());
        };
        let Some(child_meta) = child_page.meta.as_mut() else {
            return None;
        };
        for entry in 0..ENTRIES_PER_TABLE {
            let pte = TablePage::read_pte_at(parent_phys, entry);
            if !ActivePaging::is_valid(pte) || !ActivePaging::is_user(pte) {
                continue;
            }
            let meta = &mut parent_meta[entry];
            let Some(frame) = meta.frame.as_ref().cloned() else {
                continue;
            };
            let mut perm = ActivePaging::pte_perm(pte);
            if meta.writable {
                perm |= UserPerm::WRITE;
            } else {
                perm &= !UserPerm::WRITE;
            }
            let mut child_pte = ActivePaging::encode_leaf(frame.phys_addr(), perm);
            if meta.shared {
                child_meta[entry] = PteMeta {
                    frame: Some(frame),
                    writable: meta.writable,
                    cow: false,
                    shared: true,
                    dirty: false,
                };
            } else {
                child_pte = ActivePaging::clear_write(child_pte);
                let parent_pte = ActivePaging::clear_write(pte);
                if parent_pte != pte {
                    TablePage::write_pte_at(parent_phys, entry, parent_pte);
                }
                meta.cow = true;
                child_meta[entry] = PteMeta {
                    frame: Some(frame),
                    writable: meta.writable,
                    cow: true,
                    shared: false,
                    dirty: false,
                };
            }
            TablePage::write_pte_at(child_phys, entry, child_pte);
        }
        Some(())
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

    /// Switches the active hardware address space to this one.
    pub fn activate(&self) {
        switch_root(self.root_phys_addr());
    }
}
