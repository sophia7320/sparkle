//! DMA memory backed by a static BSS pool (no free).

const POOL_SIZE: usize = 64 * 1024;

#[repr(align(4096))]
struct Pool([u8; POOL_SIZE]);

static mut POOL: Pool = Pool([0; POOL_SIZE]);
static mut NEXT: usize = 0;

/// DMA buffer allocated from a static, identity-mapped pool.
///
/// Allocation is single-threaded (B0) usage. Dropping the buffer does not
/// return its memory to the pool.
pub struct DmaBuffer {
    addr: usize,
    len: usize,
}

impl DmaBuffer {
    pub fn alloc(size: usize, align: usize) -> Option<Self> {
        assert!(
            align.is_power_of_two(),
            "DMA alignment must be a power of two"
        );
        let next = core::ptr::addr_of_mut!(NEXT);
        let pool = unsafe { core::ptr::addr_of_mut!(POOL.0) as *mut u8 };
        let pool_addr = pool as usize;
        let offset = unsafe { *next };
        let aligned = offset.checked_add(align - 1)? & !(align - 1);
        let end = aligned.checked_add(size)?;
        if end > POOL_SIZE {
            return None;
        }
        unsafe {
            *next = end;
        }
        Some(Self {
            addr: pool_addr + aligned,
            len: size,
        })
    }

    pub fn phys_addr(&self) -> usize {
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

    pub fn read_u8(&self, offset: usize) -> u8 {
        self.check(offset, 1);
        unsafe { ((self.addr + offset) as *const u8).read_volatile() }
    }

    pub fn read_u16(&self, offset: usize) -> u16 {
        self.check(offset, 2);
        unsafe { ((self.addr + offset) as *const u16).read_volatile() }
    }

    pub fn read_u32(&self, offset: usize) -> u32 {
        self.check(offset, 4);
        unsafe { ((self.addr + offset) as *const u32).read_volatile() }
    }

    pub fn read_u64(&self, offset: usize) -> u64 {
        self.check(offset, 8);
        unsafe { ((self.addr + offset) as *const u64).read_volatile() }
    }

    pub fn write_u8(&mut self, offset: usize, value: u8) {
        self.check(offset, 1);
        unsafe { ((self.addr + offset) as *mut u8).write_volatile(value) }
    }

    pub fn write_u16(&mut self, offset: usize, value: u16) {
        self.check(offset, 2);
        unsafe { ((self.addr + offset) as *mut u16).write_volatile(value) }
    }

    pub fn write_u32(&mut self, offset: usize, value: u32) {
        self.check(offset, 4);
        unsafe { ((self.addr + offset) as *mut u32).write_volatile(value) }
    }

    pub fn write_u64(&mut self, offset: usize, value: u64) {
        self.check(offset, 8);
        unsafe { ((self.addr + offset) as *mut u64).write_volatile(value) }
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
