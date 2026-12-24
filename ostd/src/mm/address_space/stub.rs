//! Address-space support for loongarch64 (not implemented yet).

use crate::mm::{UserAddr, UserPerm};

pub struct AddressSpace;

impl AddressSpace {
    pub fn new() -> Option<Self> {
        None
    }

    pub fn map_user_page(&mut self, _va: UserAddr, _perm: UserPerm) -> bool {
        false
    }

    pub fn set_user_page_perm(&mut self, _va: UserAddr, _perm: UserPerm) -> bool {
        false
    }

    /// Runs `f` with page-wise mutable user buffers for `[addr, addr + len)`.
    pub fn with_user_write<R>(
        &mut self,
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

pub fn enter_user(_space: &AddressSpace, _entry: UserAddr, _stack_top: UserAddr) -> ! {
    crate::hal::halt()
}
