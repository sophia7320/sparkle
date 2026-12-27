use alloc_crate::sync::Arc;
use alloc_crate::vec::Vec;

use crate::mm::{FrameTracker, MemoryAddr, PAGE_SIZE, PhysAddr};
use crate::sync::RwLock;

use super::ENTRIES_PER_TABLE;

/// Physical page number of a page table's root page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootPageNumber(usize);

impl RootPageNumber {
    pub const fn from_phys(phys_addr: PhysAddr) -> Self {
        Self(phys_addr.as_usize() / PAGE_SIZE)
    }

    pub const fn pfn(self) -> usize {
        self.0
    }

    pub const fn phys_addr(self) -> PhysAddr {
        PhysAddr::from_usize(self.0 * PAGE_SIZE)
    }
}

/// Per-PTE metadata owned by a page-table page descriptor.
#[derive(Default)]
#[allow(dead_code)]
pub(super) struct PteMeta {
    pub(super) frame: Option<Arc<FrameTracker>>,
    pub(super) writable: bool,
    pub(super) cow: bool,
    pub(super) shared: bool,
    pub(super) dirty: bool,
}

/// Descriptor for one page-table page: its frame, per-PTE metadata, and lock.
pub(super) struct TablePage {
    frame: FrameTracker,
    pub(super) meta: Option<Vec<PteMeta>>,
    pub(super) lock: RwLock<()>,
}

impl TablePage {
    pub(super) fn new() -> Option<Self> {
        let frame = FrameTracker::alloc_zeroed(1)?;
        Some(Self {
            frame,
            meta: None,
            lock: RwLock::new(()),
        })
    }

    pub(super) fn ensure_meta(&mut self) -> bool {
        if self.meta.is_some() {
            return true;
        }
        let mut meta = Vec::new();
        if meta.try_reserve(ENTRIES_PER_TABLE).is_err() {
            return false;
        }
        meta.resize_with(ENTRIES_PER_TABLE, PteMeta::default);
        self.meta = Some(meta);
        true
    }

    pub(super) fn phys_addr(&self) -> PhysAddr {
        self.frame.phys_addr()
    }

    pub(super) fn read_pte(&self, entry_index: usize) -> u64 {
        Self::read_pte_at(self.phys_addr(), entry_index)
    }

    pub(super) fn read_pte_at(phys: PhysAddr, entry_index: usize) -> u64 {
        let addr = phys.add(entry_index * 8).as_usize();
        // SAFETY: entry_index is within the allocated page-table page.
        unsafe { (addr as *const u64).read_volatile() }
    }

    pub(super) fn write_pte_at(phys: PhysAddr, entry_index: usize, value: u64) {
        let addr = phys.add(entry_index * 8).as_usize();
        // SAFETY: entry_index is within the allocated page-table page.
        unsafe { (addr as *mut u64).write_volatile(value) }
    }
}
