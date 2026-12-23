//! Safe volatile access to memory-mapped I/O regions.

use crate::mm::PhysAddr;

pub struct MmioRegion {
    phys: PhysAddr,
    len: usize,
}

impl MmioRegion {
    pub fn new(phys: PhysAddr, len: usize) -> Self {
        Self { phys, len }
    }

    pub fn base(&self) -> PhysAddr {
        self.phys
    }

    fn check(&self, offset: usize, size: usize) {
        assert!(
            offset <= self.len && self.len - offset >= size,
            "MMIO access out of bounds"
        );
    }

    pub fn read8(&self, offset: usize) -> u8 {
        self.check(offset, 1);
        unsafe { ((self.phys.as_usize() + offset) as *const u8).read_volatile() }
    }

    pub fn read16(&self, offset: usize) -> u16 {
        self.check(offset, 2);
        unsafe { ((self.phys.as_usize() + offset) as *const u16).read_volatile() }
    }

    pub fn read32(&self, offset: usize) -> u32 {
        self.check(offset, 4);
        unsafe { ((self.phys.as_usize() + offset) as *const u32).read_volatile() }
    }

    pub fn read64(&self, offset: usize) -> u64 {
        self.check(offset, 8);
        unsafe { ((self.phys.as_usize() + offset) as *const u64).read_volatile() }
    }

    pub fn write8(&self, offset: usize, value: u8) {
        self.check(offset, 1);
        unsafe { ((self.phys.as_usize() + offset) as *mut u8).write_volatile(value) }
    }

    pub fn write16(&self, offset: usize, value: u16) {
        self.check(offset, 2);
        unsafe { ((self.phys.as_usize() + offset) as *mut u16).write_volatile(value) }
    }

    pub fn write32(&self, offset: usize, value: u32) {
        self.check(offset, 4);
        unsafe { ((self.phys.as_usize() + offset) as *mut u32).write_volatile(value) }
    }

    pub fn write64(&self, offset: usize, value: u64) {
        self.check(offset, 8);
        unsafe { ((self.phys.as_usize() + offset) as *mut u64).write_volatile(value) }
    }
}
