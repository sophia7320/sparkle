//! Page-table stub for targets without a paging implementation yet.

use alloc_crate::vec::Vec;

use crate::mm::{PhysAddr, UserAddr, UserPerm};

/// Physical page number of a page table's root page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootPageNumber(usize);

impl RootPageNumber {
    pub const fn from_phys(phys_addr: PhysAddr) -> Self {
        Self(phys_addr.as_usize())
    }

    pub const fn pfn(self) -> usize {
        self.0
    }

    pub const fn phys_addr(self) -> PhysAddr {
        PhysAddr::from_usize(self.0)
    }
}

/// Page-table stub.
pub struct PageTable;

impl PageTable {
    pub fn new() -> Option<Self> {
        None
    }

    pub fn root_number(&self) -> RootPageNumber {
        RootPageNumber(0)
    }

    pub(crate) fn root_phys_addr(&self) -> PhysAddr {
        PhysAddr::from_usize(0)
    }

    pub fn map_user_page(&mut self, _va: UserAddr, _perm: UserPerm) -> bool {
        false
    }

    pub fn set_user_page_perm(&mut self, _va: UserAddr, _perm: UserPerm) -> bool {
        false
    }

    pub fn unmap_user_page(&mut self, _va: UserAddr) -> bool {
        false
    }

    pub fn fork(&self) -> Option<Self> {
        None
    }

    pub unsafe fn translated_byte_buffer<'a>(
        &'a self,
        _addr: UserAddr,
        _len: usize,
    ) -> Option<Vec<&'a mut [u8]>> {
        None
    }

    pub unsafe fn translated_byte_buffer_ro<'a>(
        &'a self,
        _addr: UserAddr,
        _len: usize,
    ) -> Option<Vec<&'a [u8]>> {
        None
    }

    pub fn with_user_read<R>(
        &self,
        _addr: UserAddr,
        _len: usize,
        _f: impl FnOnce(&[&[u8]]) -> R,
    ) -> Option<R> {
        None
    }

    pub fn with_user_write<R>(
        &self,
        _addr: UserAddr,
        _len: usize,
        _f: impl FnOnce(&mut [&mut [u8]]) -> R,
    ) -> Option<R> {
        None
    }

    pub fn read_user(&self, _addr: UserAddr, _data: &mut [u8]) -> bool {
        false
    }

    pub fn write_user(&self, _addr: UserAddr, _data: &[u8]) -> bool {
        false
    }
}
