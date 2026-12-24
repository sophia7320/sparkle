//! Address-space support for loongarch64 (not implemented yet).

use alloc_crate::vec::Vec;

use crate::mm::UserAddr;

pub struct AddressSpace;

impl AddressSpace {
    pub fn new() -> Option<Self> {
        None
    }

    pub fn map_user_page(&mut self, _va: UserAddr, _perm: u8) -> bool {
        false
    }

    pub fn set_user_page_perm(&mut self, _va: UserAddr, _perm: u8) -> bool {
        false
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

    pub fn read_user(&self, _addr: UserAddr, _data: &mut [u8]) -> bool {
        false
    }

    pub fn write_user(&self, _addr: UserAddr, _data: &[u8]) -> bool {
        false
    }
}

pub fn enter_user(_space: &AddressSpace, _entry: UserAddr, _stack_top: UserAddr) -> ! {
    crate::hal::halt()
}
