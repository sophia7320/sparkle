//! Architecture-neutral address-space traversal, COW, and user-memory access.

use alloc_crate::vec::Vec;

use crate::hal::paging::Arch as ActivePaging;
use crate::hal::switch_root;
use crate::mm::{MemoryAddr, PagingArch, PhysAddr};

mod fork;
mod mapping;
mod page;
mod user;

pub use page::RootPageNumber;
use page::{PteMeta, TablePage};

const INDEX_BITS: usize = 9;
pub(super) const ENTRIES_PER_TABLE: usize = 1 << INDEX_BITS;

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

    /// Switches the active hardware address space to this one.
    pub fn activate(&self) {
        switch_root(self.root_phys_addr());
    }
}
