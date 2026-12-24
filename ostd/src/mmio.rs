//! Safe volatile access to memory-mapped I/O regions.

use crate::mm::PhysAddr;

pub struct MmioRegion {
    phys: PhysAddr,
    len: usize,
}

impl MmioRegion {
    pub fn new(phys: PhysAddr, len: usize) -> Self {
        assert_eq!(phys.as_usize() % 8, 0, "MMIO base must be 8-byte aligned");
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

    fn check_aligned(&self, offset: usize, align: usize) {
        self.check(offset, align);
        assert_eq!(offset % align, 0, "MMIO access must be aligned");
    }

    pub fn read8(&self, offset: usize) -> u8 {
        self.check(offset, 1);
        // SAFETY: bounds checked above; u8 has no alignment requirement.
        unsafe { ((self.phys.as_usize() + offset) as *const u8).read_volatile() }
    }

    pub fn read16(&self, offset: usize) -> u16 {
        self.check_aligned(offset, 2);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.phys.as_usize() + offset) as *const u16).read_volatile() }
    }

    pub fn read32(&self, offset: usize) -> u32 {
        self.check_aligned(offset, 4);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.phys.as_usize() + offset) as *const u32).read_volatile() }
    }

    pub fn read64(&self, offset: usize) -> u64 {
        self.check_aligned(offset, 8);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.phys.as_usize() + offset) as *const u64).read_volatile() }
    }

    pub fn write8(&self, offset: usize, value: u8) {
        self.check(offset, 1);
        // SAFETY: bounds checked above; u8 has no alignment requirement.
        unsafe { ((self.phys.as_usize() + offset) as *mut u8).write_volatile(value) }
    }

    pub fn write16(&self, offset: usize, value: u16) {
        self.check_aligned(offset, 2);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.phys.as_usize() + offset) as *mut u16).write_volatile(value) }
    }

    pub fn write32(&self, offset: usize, value: u32) {
        self.check_aligned(offset, 4);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.phys.as_usize() + offset) as *mut u32).write_volatile(value) }
    }

    pub fn write64(&self, offset: usize, value: u64) {
        self.check_aligned(offset, 8);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.phys.as_usize() + offset) as *mut u64).write_volatile(value) }
    }
}
