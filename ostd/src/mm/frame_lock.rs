//! Global page-frame content locks indexed directly by physical frame number.

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::hal::{FRAME_POOL_BYTES, PAGE_SIZE};
use crate::mm::PhysAddr;
use crate::sync::RwLock;

const FRAME_LOCK_COUNT: usize = FRAME_POOL_BYTES / PAGE_SIZE;

#[allow(dead_code)]
static FRAME_LOCKS: [RwLock<()>; FRAME_LOCK_COUNT] = [const { RwLock::new(()) }; FRAME_LOCK_COUNT];
static FRAME_LOCK_BASE: AtomicUsize = AtomicUsize::new(0);
static FRAME_LOCK_LIMIT: AtomicUsize = AtomicUsize::new(0);

/// Initializes the frame-lock index for the managed physical range.
pub(crate) fn init(start: PhysAddr, end: PhysAddr) {
    let start = start.as_usize();
    let end = end.as_usize();
    let count = (end - start) / PAGE_SIZE;
    assert!(
        count <= FRAME_LOCK_COUNT,
        "frame pool exceeds the configured frame-lock table"
    );
    FRAME_LOCK_BASE.store(start, Ordering::Release);
    FRAME_LOCK_LIMIT.store(count, Ordering::Release);
}

/// Returns the content lock for a managed physical page.
#[allow(dead_code)]
pub(crate) fn lock_for(phys: PhysAddr) -> Option<&'static RwLock<()>> {
    let raw = phys.as_usize();
    let base = FRAME_LOCK_BASE.load(Ordering::Acquire);
    let limit = FRAME_LOCK_LIMIT.load(Ordering::Acquire);
    if raw < base {
        return None;
    }
    let index = (raw - base) / PAGE_SIZE;
    (index < limit).then(|| &FRAME_LOCKS[index])
}

/// Checks the frame-lock table's range, indexing, and exclusion invariants.
pub(crate) fn self_check() -> Result<(), &'static str> {
    let base = FRAME_LOCK_BASE.load(Ordering::Acquire);
    let limit = FRAME_LOCK_LIMIT.load(Ordering::Acquire);
    if limit == 0 || limit > FRAME_LOCK_COUNT {
        return Err("frame-lock table is not initialized");
    }
    if let Some(below) = base.checked_sub(PAGE_SIZE) {
        if lock_for(PhysAddr::from_usize(below)).is_some() {
            return Err("frame below the pool has a lock");
        }
    }
    let end = limit
        .checked_mul(PAGE_SIZE)
        .and_then(|span| base.checked_add(span))
        .ok_or("frame-lock pool range overflows")?;
    if lock_for(PhysAddr::from_usize(end)).is_some() {
        return Err("frame past the pool has a lock");
    }
    for (index, lock) in FRAME_LOCKS.iter().enumerate().take(limit) {
        let phys = PhysAddr::from_usize(base + index * PAGE_SIZE);
        let Some(mapped) = lock_for(phys) else {
            return Err("managed frame has no lock");
        };
        if !core::ptr::eq(mapped, lock) {
            return Err("managed frame maps to the wrong lock");
        }
    }
    let first = lock_for(PhysAddr::from_usize(base)).ok_or("base frame has no lock")?;
    let second =
        lock_for(PhysAddr::from_usize(base + PAGE_SIZE)).ok_or("second frame has no lock")?;
    if core::ptr::eq(first, second) {
        return Err("adjacent frames alias one lock");
    }
    {
        let _held = first.try_write().ok_or("write lock unavailable")?;
        if first.try_read().is_some() || first.try_write().is_some() {
            return Err("write lock does not exclude access");
        }
        if second.try_write().is_none() {
            return Err("adjacent frame is the same lock");
        }
    }
    {
        let _held = first.try_read().ok_or("read lock unavailable")?;
        if first.try_write().is_some() {
            return Err("read lock does not exclude a writer");
        }
        if first.try_read().is_none() {
            return Err("read lock rejects another reader");
        }
    }
    Ok(())
}
