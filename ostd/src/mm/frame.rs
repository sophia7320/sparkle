//! RAII tracking for physically contiguous frames.

use super::{MemoryAddr, PAGE_SIZE, PhysAddr, alloc_pages, free_pages, lock_page_write};

/// Owns a contiguous, power-of-two-sized range of physical frames.
///
/// Dropping a `FrameTracker` returns its frames to the physical page
/// allocator. It is intentionally not `Copy`/`Clone`: moving transfers
/// ownership, and a frame cannot be freed twice.
#[derive(Debug)]
pub struct FrameTracker {
    base: PhysAddr,
    pages: usize,
}

impl FrameTracker {
    /// Allocates `pages` contiguous pages, rounded up to a power of two.
    pub fn alloc(pages: usize) -> Option<Self> {
        if pages == 0 {
            return None;
        }
        let pages = pages.checked_next_power_of_two()?;
        let base = alloc_pages(pages)?;
        Some(Self { base, pages })
    }

    /// Allocates and zeroes `pages` contiguous pages.
    pub fn alloc_zeroed(pages: usize) -> Option<Self> {
        let frame = Self::alloc(pages)?;
        for index in 0..frame.pages {
            let page = frame.base.add(index * PAGE_SIZE);
            let _guard = lock_page_write(page);
            // SAFETY: the page is allocated to this frame and locked for writing.
            unsafe {
                core::ptr::write_bytes(page.as_usize() as *mut u8, 0, PAGE_SIZE);
            }
        }
        Some(frame)
    }

    /// Physical base address of the first page.
    pub fn phys_addr(&self) -> PhysAddr {
        self.base
    }

    /// Physical page number of the first page.
    pub fn pfn(&self) -> usize {
        self.base.as_usize() / PAGE_SIZE
    }

    /// Number of allocated pages (already rounded to a power of two).
    pub fn page_count(&self) -> usize {
        self.pages
    }

    /// Size of the allocation in bytes.
    pub fn size(&self) -> usize {
        self.pages * PAGE_SIZE
    }

    /// Transfers ownership to the caller without freeing on drop.
    ///
    /// The caller becomes responsible for returning the frames to the
    /// allocator exactly once.
    pub fn leak(self) -> PhysAddr {
        let base = self.base;
        core::mem::forget(self);
        base
    }

    /// Alias for [`Self::leak`], returning the physical base address.
    pub fn into_raw(self) -> PhysAddr {
        self.leak()
    }
}

impl Drop for FrameTracker {
    fn drop(&mut self) {
        free_pages(self.base, self.pages);
    }
}
