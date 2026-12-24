//! Architecture-neutral user address-space wrapper.

use crate::hal::enter_user_root;
use crate::hal::switch_root;
use crate::mm::{PhysAddr, UserAddr, UserPerm};

pub use crate::hal::paging::{PageTable, RootPageNumber};

/// User address space backed by a page table.
pub struct AddressSpace {
    page_table: PageTable,
}

/// Switches to U-mode at `entry` with a user stack at `stack_top`.
pub fn enter_user(space: &AddressSpace, entry: UserAddr, stack_top: UserAddr) -> ! {
    enter_user_root(space.page_table.root_phys_addr(), entry, stack_top)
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

    /// Runs `f` with page-wise mutable user buffers for `[addr, addr + len)`.
    pub fn with_user_write<R>(
        &mut self,
        addr: UserAddr,
        len: usize,
        f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R> {
        // SAFETY: `&mut self` prevents concurrent mutation of this address
        // space or overlapping user-buffer access during the closure.
        let mut buffers = unsafe { self.page_table.translated_byte_buffer(addr, len) }?;
        Some(f(&mut buffers))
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
