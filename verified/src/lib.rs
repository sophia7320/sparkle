#![no_std]

//! Formally verified primitives for sparkle.
//!
//! Every item in this crate is verified by Verus (`make verify`) and is also
//! compiled as normal `no_std` Rust into the kernel.

use vstd::prelude::*;

verus! {

/// Page size of sparkle's address space.
pub const PAGE_SIZE: usize = 4096;

/// Returns whether `addr` is aligned to `PAGE_SIZE`.
pub fn is_page_aligned(addr: usize) -> (aligned: bool)
    ensures
        aligned <==> addr % PAGE_SIZE == 0,
{
    addr % PAGE_SIZE == 0
}

/// Rounds `addr` down to the nearest page boundary.
pub fn align_down(addr: usize) -> (aligned: usize)
    ensures
        aligned <= addr,
        addr - aligned < PAGE_SIZE,
        aligned % PAGE_SIZE == 0,
{
    addr - addr % PAGE_SIZE
}

/// Rounds `addr` up to the nearest page boundary, returning `None` on overflow.
pub fn align_up(addr: usize) -> (aligned: Option<usize>)
    ensures
        match aligned {
            Some(a) => a >= addr && a - addr < PAGE_SIZE && a % PAGE_SIZE == 0,
            None => addr > usize::MAX - (PAGE_SIZE - 1),
        },
{
    let rem = addr % PAGE_SIZE;
    if rem == 0 {
        Some(addr)
    } else {
        let offset = PAGE_SIZE - rem;
        if addr > usize::MAX - offset {
            None
        } else {
            Some(addr + offset)
        }
    }
}

} // verus!
