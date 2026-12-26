//! Architecture-neutral user address-space wrapper.

use crate::hal::switch_root;
use crate::mm::{PhysAddr, UserAddr, UserPerm};

pub use crate::hal::paging::{PageTable, RootPageNumber};

/// User address space backed by a page table.
pub struct AddressSpace {
    page_table: PageTable,
}

impl AddressSpace {
    pub fn new() -> Option<Self> {
        Some(Self {
            page_table: PageTable::new()?,
        })
    }

    pub fn map_user_page(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.page_table.map_user_page(va, perm)
    }

    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.page_table.set_user_page_perm(va, perm)
    }

    /// Runs `f` with page-wise read-only user byte slices. Page-table-page
    /// read guards are held for the duration of the closure.
    ///
    /// The closure must not perform blocking I/O or heavy computation.
    pub fn with_user_read<R>(
        &self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&[&[u8]]) -> R,
    ) -> Option<R> {
        self.page_table.with_user_read(addr, len, f)
    }

    /// Runs `f` with page-wise mutable user byte slices. Page-table-page
    /// write guards are held for the duration of the closure.
    ///
    /// The closure must not perform blocking I/O or heavy computation.
    pub fn with_user_write<R>(
        &mut self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R> {
        self.page_table.with_user_write(addr, len, f)
    }

    pub fn read_user(&self, addr: UserAddr, data: &mut [u8]) -> bool {
        self.page_table.read_user(addr, data)
    }

    pub fn write_user(&mut self, addr: UserAddr, data: &[u8]) -> bool {
        self.page_table.write_user(addr, data)
    }

    /// Resolves a copy-on-write fault at `va` by installing a private page.
    pub fn resolve_cow(&mut self, va: UserAddr) -> bool {
        self.page_table.resolve_cow(va)
    }

    /// Creates a copy-on-write child address space.
    pub fn fork(&mut self) -> Option<Self> {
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
        switch_root(self.page_table.root_phys_addr());
    }

    /// Returns the physical address of the root page table.
    pub fn root_phys_addr(&self) -> PhysAddr {
        self.page_table.root_phys_addr()
    }
}
