//! DMA memory backed by a static BSS pool (no free).

use vstd::prelude::*;

verus! {

pub(crate) const POOL_SIZE: usize = 64 * 1024;

/// Computes `(aligned_offset, end_offset)` for a bump allocation.
/// Returns `None` on overflow or when the allocation exceeds the pool.
pub(crate) fn alloc_layout(offset: usize, size: usize, align: usize) -> (r: Option<(usize, usize)>)
    requires
        align > 0,
    ensures
        match r {
            Some((aligned, end)) => {
                aligned % align == 0
                && aligned >= offset
                && aligned - offset < align
                && end == aligned + size
                && end <= POOL_SIZE
            },
            None => true,
        },
{
    let rem = offset % align;
    let pad = if rem == 0 { 0 } else { align - rem };
    if offset > usize::MAX - pad {
        return None;
    }
    let aligned = offset + pad;
    proof {
        broadcast use vstd::arithmetic::mul::group_mul_is_commutative_and_distributive;
        let a: int = align as int;
        let o: int = offset as int;
        let r: int = rem as int;
        let p: int = pad as int;
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(o, a);
        if r == 0 {
            assert(p == 0);
            assert(o % a == 0);
            assert(aligned as int == o);
        } else {
            assert(p == a - r);
            assert(aligned as int == o + (a - r));
            assert(o == a * (o / a) + r);
            assert(a * ((o / a) + 1) == a * (o / a) + a);
            assert(o + (a - r) == a * ((o / a) + 1));
            vstd::arithmetic::div_mod::lemma_mod_multiples_basic((o / a) + 1, a);
        }
        assert(aligned as int % a == 0);
        assert(aligned >= offset);
        assert(aligned - offset < align);
    }
    if aligned > usize::MAX - size {
        return None;
    }
    let end = aligned + size;
    if end > POOL_SIZE {
        return None;
    }
    Some((aligned, end))
}

/// Monotonic bump property: the next allocation starts at or after the previous end.
pub(crate) proof fn lemma_bump_no_overlap(
    prev_offset: usize,
    size: usize,
    align: usize,
    aligned: usize,
    end: usize,
    next_offset: usize,
)
    requires
        aligned >= prev_offset,
        end == aligned + size,
        next_offset == end,
    ensures
        next_offset >= prev_offset + size,
{
}

} // verus!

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
        let (aligned, end) = alloc_layout(offset, size, align)?;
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
