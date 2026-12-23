//! Architecture-independent address-space policy for riscv64.

use alloc_crate::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::hal::enter_user_root;
use crate::hal::paging::{PTE_A, PTE_D, PTE_FLAGS, PTE_R, PTE_U, PTE_V, PTE_W, PTE_X};
use crate::hal::{flush_tlb, kernel_identity_range, mmio_identity_range, switch_root};
use crate::mm::{
    FrameTracker, MemoryAddr, PAGE_SIZE, PhysAddr, UserAddr, VirtAddr, lock_page_read,
    lock_page_write,
};
use crate::sync::RwLock;

pub const USER_PERM_READ: u8 = 1;
pub const USER_PERM_WRITE: u8 = 2;
pub const USER_PERM_EXEC: u8 = 4;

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

/// User address space backed by a page table.
pub struct AddressSpace {
    page_table: PageTable,
}

/// Per-PTE metadata owned by a page-table page descriptor.
#[allow(dead_code)]
struct PteMeta {
    frame: Option<FrameTracker>,
    writable: bool,
    cow: bool,
    dirty: bool,
}

impl PteMeta {
    fn empty() -> Self {
        Self {
            frame: None,
            writable: false,
            cow: false,
            dirty: false,
        }
    }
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
        for _ in 0..512 {
            meta.push(PteMeta::empty());
        }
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
        let mut table = Self { root, tables };
        if !table.map_kernel_identity() {
            return None;
        }
        Some(table)
    }

    pub fn root_number(&self) -> RootPageNumber {
        self.root
    }

    fn root_phys_addr(&self) -> PhysAddr {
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
        unsafe { (addr as *const u64).read_volatile() }
    }

    fn write_entry(&mut self, table_index: usize, entry_index: usize, value: u64) {
        let table = &mut self.tables[table_index];
        let _guard = table.lock.write();
        let addr = table.phys_addr().add(entry_index * 8).as_usize();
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
        unsafe { (addr as *mut u64).write_volatile(value) }
        table.meta[entry_index].writable = writable;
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

    fn translate(&self, va: VirtAddr, write: bool) -> Option<PhysAddr> {
        let raw = va.as_usize();
        if raw >= (1usize << 39) {
            return None;
        }
        let need = if write { PTE_W } else { PTE_R };
        let va = raw;
        let vpn2 = (va >> 30) & 0x1ff;
        let vpn1 = (va >> 21) & 0x1ff;
        let vpn0 = (va >> 12) & 0x1ff;
        let pte2 = self.read_entry(0, vpn2);
        if pte2 & PTE_V == 0 || pte2 & (PTE_R | PTE_W | PTE_X) != 0 {
            return None;
        }
        let table1 = self.table_index(pte_phys(pte2)?)?;
        let pte1 = self.read_entry(table1, vpn1);
        if pte1 & PTE_V == 0 {
            return None;
        }
        if pte1 & (PTE_R | PTE_W | PTE_X) != 0 {
            if pte1 & PTE_U == 0 || pte1 & need == 0 {
                return None;
            }
            let base = pte_phys(pte1)?;
            return Some(base.add(va & (2 * 1024 * 1024 - 1)));
        }
        let table0 = self.table_index(pte_phys(pte1)?)?;
        let pte0 = self.read_entry(table0, vpn0);
        if pte0 & PTE_V == 0 || pte0 & PTE_U == 0 || pte0 & need == 0 {
            return None;
        }
        Some(pte_phys(pte0)?.add(va & (PAGE_SIZE - 1)))
    }

    /// Maps a zeroed user page at `va`. If a user page already exists at
    /// `va`, its permissions are extended. Returns false on conflict or OOM.
    pub fn map_user_page(&mut self, va: UserAddr, perm: u8) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= (1usize << 39) {
            return false;
        }
        let flags = user_flags(perm);
        if let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) {
            if pte & PTE_U == 0 {
                return false;
            }
            let updated = (pte & !(PTE_R | PTE_W | PTE_X)) | flags;
            self.update_entry_perm(table, entry, updated, perm & USER_PERM_WRITE != 0);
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
            frame: Some(frame),
            writable: perm & USER_PERM_WRITE != 0,
            cow: false,
            dirty: false,
        };
        let pte = ((phys.as_usize() as u64) >> 12) << 10 | flags;
        self.write_entry_meta(table0, vpn0, pte, meta);
        true
    }

    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: u8) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if pte & PTE_U == 0 {
            return false;
        }
        let updated = (pte & !(PTE_R | PTE_W | PTE_X)) | user_flags(perm);
        self.update_entry_perm(table, entry, updated, perm & USER_PERM_WRITE != 0);
        true
    }
    /// Removes a user mapping at `va`, releasing its backing frame.
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        if va.as_usize() >= (1usize << 39) {
            return false;
        }
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if pte & PTE_U == 0 {
            return false;
        }
        self.write_entry_meta(table, entry, 0, PteMeta::empty());
        flush_tlb();
        true
    }

    /// Creates an independent copy of all user mappings and their contents.
    pub fn fork(&self) -> Option<Self> {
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
                    let va = UserAddr::from_usize(
                        (vpn2 << 30) | (vpn1 << 21) | (vpn0 << 12),
                    );
                    let perm = pte_to_perm(pte0);
                    if !child.map_user_page(va, perm | USER_PERM_WRITE) {
                        return None;
                    }
                    let src = pte_phys(pte0)?;
                    let mut page = [0u8; PAGE_SIZE];
                    let _guard = lock_page_read(src.align_down_4k());
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            src.as_usize() as *const u8,
                            page.as_mut_ptr(),
                            PAGE_SIZE,
                        );
                    }
                    drop(_guard);
                    if !child.write_user(va, &page) {
                        return None;
                    }
                    if !child.set_user_page_perm(va, perm) {
                        return None;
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

    pub fn read_user(&self, addr: UserAddr, data: &mut [u8]) -> bool {
        let mut done = 0usize;
        let addr = addr.as_usize();
        while done < data.len() {
            let Some(va) = addr.checked_add(done) else {
                return false;
            };
            let Some(pa) = self.translate(VirtAddr::from_usize(va), false) else {
                return false;
            };
            let page_off = va & (PAGE_SIZE - 1);
            let chunk = core::cmp::min(data.len() - done, PAGE_SIZE - page_off);
            let _guard = lock_page_read(pa.align_down_4k());
            unsafe {
                core::ptr::copy_nonoverlapping(
                    pa.as_usize() as *const u8,
                    data.as_mut_ptr().add(done),
                    chunk,
                );
            }
            done += chunk;
        }
        true
    }

    pub fn write_user(&self, addr: UserAddr, data: &[u8]) -> bool {
        let mut done = 0usize;
        let addr = addr.as_usize();
        while done < data.len() {
            let Some(va) = addr.checked_add(done) else {
                return false;
            };
            let Some(pa) = self.translate(VirtAddr::from_usize(va), true) else {
                return false;
            };
            let page_off = va & (PAGE_SIZE - 1);
            let chunk = core::cmp::min(data.len() - done, PAGE_SIZE - page_off);
            let _guard = lock_page_write(pa.align_down_4k());
            unsafe {
                core::ptr::copy_nonoverlapping(
                    data.as_ptr().add(done),
                    pa.as_usize() as *mut u8,
                    chunk,
                );
            }
            done += chunk;
        }
        true
    }
}

fn pte_to_perm(pte: u64) -> u8 {
    let mut perm = 0;
    if pte & PTE_R != 0 {
        perm |= USER_PERM_READ;
    }
    if pte & PTE_W != 0 {
        perm |= USER_PERM_WRITE;
    }
    if pte & PTE_X != 0 {
        perm |= USER_PERM_EXEC;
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

fn user_flags(perm: u8) -> u64 {
    let mut flags = PTE_V | PTE_U | PTE_A | PTE_D;
    if perm & USER_PERM_READ != 0 {
        flags |= PTE_R;
    }
    if perm & USER_PERM_WRITE != 0 {
        flags |= PTE_R | PTE_W;
    }
    if perm & USER_PERM_EXEC != 0 {
        flags |= PTE_X;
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
    if end > (1usize << 39) {
        return None;
    }
    let first_page = addr & !(PAGE_SIZE - 1);
    let last_page = (end - 1) & !(PAGE_SIZE - 1);
    let pages = ((last_page - first_page) >> 12) + 1;
    let mut buffers = Vec::new();
    if buffers.try_reserve(pages).is_err() {
        return None;
    }
    let mut start = addr;
    while start < end {
        let page_off = start & (PAGE_SIZE - 1);
        let chunk = core::cmp::min(end - start, PAGE_SIZE - page_off);
        let pa = space.translate(VirtAddr::from_usize(start), true)?;
        let slice =
            unsafe { core::slice::from_raw_parts_mut(pa.as_usize() as *mut u8, chunk) };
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
    if end > (1usize << 39) {
        return None;
    }
    let first_page = addr & !(PAGE_SIZE - 1);
    let last_page = (end - 1) & !(PAGE_SIZE - 1);
    let pages = ((last_page - first_page) >> 12) + 1;
    let mut buffers = Vec::new();
    if buffers.try_reserve(pages).is_err() {
        return None;
    }
    let mut start = addr;
    while start < end {
        let page_off = start & (PAGE_SIZE - 1);
        let chunk = core::cmp::min(end - start, PAGE_SIZE - page_off);
        let pa = space.translate(VirtAddr::from_usize(start), false)?;
        let slice = unsafe { core::slice::from_raw_parts(pa.as_usize() as *const u8, chunk) };
        buffers.push(slice);
        start += chunk;
    }
    Some(buffers)
}

static ACTIVE_SPACE: AtomicUsize = AtomicUsize::new(0);

/// Copies bytes from the current user address space into kernel memory.
pub fn copy_from_user(addr: UserAddr, dst: &mut [u8]) -> bool {
    let ptr = ACTIVE_SPACE.load(Ordering::Acquire);
    if ptr == 0 {
        return false;
    }
    let space = unsafe { &*(ptr as *const AddressSpace) };
    space.page_table.read_user(addr, dst)
}

/// Copies bytes from kernel memory into the current user address space.
pub fn copy_to_user(addr: UserAddr, src: &[u8]) -> bool {
    let ptr = ACTIVE_SPACE.load(Ordering::Acquire);
    if ptr == 0 {
        return false;
    }
    let space = unsafe { &*(ptr as *const AddressSpace) };
    space.page_table.write_user(addr, src)
}


/// Switches to U-mode at `entry` with a user stack at `stack_top`.
pub fn enter_user(space: &AddressSpace, entry: UserAddr, stack_top: UserAddr) -> ! {
    ACTIVE_SPACE.store(space as *const AddressSpace as usize, Ordering::Release);
    enter_user_root(space.page_table.root_phys_addr(), entry, stack_top)
}

impl AddressSpace {
    pub fn new() -> Option<Self> {
        Some(Self {
            page_table: PageTable::new()?,
        })
    }

    pub fn map_user_page(&mut self, va: UserAddr, perm: u8) -> bool {
        self.page_table.map_user_page(va, perm)
    }

    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: u8) -> bool {
        self.page_table.set_user_page_perm(va, perm)
    }

    pub unsafe fn translated_byte_buffer<'a>(
        &'a self,
        addr: UserAddr,
        len: usize,
    ) -> Option<Vec<&'a mut [u8]>> {
        unsafe { translate_byte_buffer_mut(&self.page_table, addr, len) }
    }

    pub unsafe fn translated_byte_buffer_ro<'a>(
        &'a self,
        addr: UserAddr,
        len: usize,
    ) -> Option<Vec<&'a [u8]>> {
        unsafe { translate_byte_buffer_ro(&self.page_table, addr, len) }
    }

    pub fn read_user(&self, addr: UserAddr, data: &mut [u8]) -> bool {
        self.page_table.read_user(addr, data)
    }

    pub fn write_user(&self, addr: UserAddr, data: &[u8]) -> bool {
        self.page_table.write_user(addr, data)
    }

    /// Deep-copies this address space into a new independent address space.
    pub fn fork(&self) -> Option<Self> {
        Some(Self {
            page_table: self.page_table.fork()?,
        })
    }

    /// Removes a user mapping at `va`.
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool {
        self.page_table.unmap_user_page(va)
    }

    /// Switches the active hardware address space to this one.
    pub fn activate(&self) {
        ACTIVE_SPACE.store(self as *const AddressSpace as usize, Ordering::Release);
        switch_root(self.page_table.root_phys_addr());
    }

    /// Returns the physical address of the root page table.
    pub fn root_phys_addr(&self) -> PhysAddr {
        self.page_table.root_phys_addr()
    }
}

/// Switches to U-mode with an already-prepared active address space.
pub fn enter_user_root_phys(
    root_phys_addr: PhysAddr,
    entry: UserAddr,
    stack_top: UserAddr,
) -> ! {
    enter_user_root(root_phys_addr, entry, stack_top)
}
