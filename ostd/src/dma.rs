//! DMA memory backed by a static BSS pool (no free).

use crate::mm::PhysAddr;

const DMA_POOL_KB: usize = match option_env!("SPARKLE_DMA_POOL_KB") {
    Some(value) => crate::config::parse_usize(value.as_bytes(), 64),
    None => 64,
};
pub(crate) const POOL_SIZE: usize = DMA_POOL_KB * 1024;

/// Computes `(aligned_offset, end_offset)` for a bump allocation.
/// Returns `None` on overflow or when the allocation exceeds the pool.
pub(crate) fn alloc_layout(offset: usize, size: usize, align: usize) -> Option<(usize, usize)> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let rem = offset % align;
    let pad = if rem == 0 { 0 } else { align - rem };
    let aligned = offset.checked_add(pad)?;
    let end = aligned.checked_add(size)?;
    if end > POOL_SIZE {
        return None;
    }
    Some((aligned, end))
}

#[repr(align(4096))]
struct Pool([u8; POOL_SIZE]);

static mut POOL: Pool = Pool([0; POOL_SIZE]);
static mut NEXT: usize = 0;

/// DMA buffer allocated from a static, identity-mapped pool.
///
/// Allocation is single-threaded (B0) usage. Dropping the buffer does not
/// return its memory to the pool.
pub struct DmaBuffer {
    addr: PhysAddr,
    len: usize,
}

impl DmaBuffer {
    pub fn alloc(size: usize, align: usize) -> Option<Self> {
        // SAFETY: `POOL` is static storage and no reference is created.
        let pool_addr = unsafe { core::ptr::addr_of_mut!(POOL.0) as usize };
        // SAFETY: DMA allocation is single-threaded and this module owns `NEXT`.
        let offset = unsafe { NEXT };
        let (aligned, end) = alloc_layout(offset, size, align)?;
        // SAFETY: same single-threaded access guarantee as the read above.
        unsafe {
            NEXT = end;
        }
        Some(Self {
            addr: PhysAddr::from_usize(pool_addr + aligned),
            len: size,
        })
    }

    pub fn phys_addr(&self) -> PhysAddr {
        self.addr
    }

    pub fn len(&self) -> usize {
        self.len
    }

    fn check(&self, offset: usize, size: usize) {
        assert!(
            offset <= self.len && self.len - offset >= size,
            "DMA buffer access out of bounds"
        );
    }

    fn check_aligned(&self, offset: usize, align: usize) {
        self.check(offset, align);
        assert_eq!(
            self.addr.as_usize() % align,
            0,
            "DMA buffer base must be aligned for typed access"
        );
        assert_eq!(offset % align, 0, "DMA buffer access must be aligned");
    }

    pub fn read_u8(&self, offset: usize) -> u8 {
        self.check(offset, 1);
        // SAFETY: bounds checked above; u8 has no alignment requirement.
        unsafe { ((self.addr.as_usize() + offset) as *const u8).read_volatile() }
    }

    pub fn read_u16(&self, offset: usize) -> u16 {
        self.check_aligned(offset, 2);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.addr.as_usize() + offset) as *const u16).read_volatile() }
    }

    pub fn read_u32(&self, offset: usize) -> u32 {
        self.check_aligned(offset, 4);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.addr.as_usize() + offset) as *const u32).read_volatile() }
    }

    pub fn read_u64(&self, offset: usize) -> u64 {
        self.check_aligned(offset, 8);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.addr.as_usize() + offset) as *const u64).read_volatile() }
    }

    pub fn write_u8(&mut self, offset: usize, value: u8) {
        self.check(offset, 1);
        // SAFETY: bounds checked above; u8 has no alignment requirement.
        unsafe { ((self.addr.as_usize() + offset) as *mut u8).write_volatile(value) }
    }

    pub fn write_u16(&mut self, offset: usize, value: u16) {
        self.check_aligned(offset, 2);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.addr.as_usize() + offset) as *mut u16).write_volatile(value) }
    }

    pub fn write_u32(&mut self, offset: usize, value: u32) {
        self.check_aligned(offset, 4);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.addr.as_usize() + offset) as *mut u32).write_volatile(value) }
    }

    pub fn write_u64(&mut self, offset: usize, value: u64) {
        self.check_aligned(offset, 8);
        // SAFETY: bounds and alignment checked above.
        unsafe { ((self.addr.as_usize() + offset) as *mut u64).write_volatile(value) }
    }

    pub fn copy_from_slice(&mut self, offset: usize, src: &[u8]) {
        self.check(offset, src.len());
        for (i, &byte) in src.iter().enumerate() {
            self.write_u8(offset + i, byte);
        }
    }

    pub fn copy_to_slice(&self, offset: usize, dst: &mut [u8]) {
        self.check(offset, dst.len());
        for (i, byte) in dst.iter_mut().enumerate() {
            *byte = self.read_u8(offset + i);
        }
    }
}
