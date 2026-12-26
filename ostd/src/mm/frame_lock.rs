//! Global page-frame content locks indexed directly by physical frame number.

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::hal::{FRAME_POOL_BYTES, PAGE_SIZE};
use crate::mm::PhysAddr;
use crate::sync::RwLock;

const FRAME_LOCK_COUNT: usize = FRAME_POOL_BYTES / PAGE_SIZE;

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
