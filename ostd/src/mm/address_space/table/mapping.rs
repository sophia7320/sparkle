use alloc_crate::sync::Arc;

use crate::hal::paging::Arch as ActivePaging;
use crate::hal::{USER_VA_LIMIT, flush_tlb};
use crate::mm::{FrameTracker, MemoryAddr, PAGE_SIZE, PagingArch, UserAddr, UserPerm, VirtAddr};

use super::AddressSpace;
use super::page::PteMeta;

impl AddressSpace {
    fn leaf_location(&self, raw: usize) -> Option<(usize, usize)> {
        let mut table = 0;
        for level in (1..ActivePaging::LEVELS).rev() {
            let pte = self.read_entry(table, Self::index(raw, level));
            if !ActivePaging::is_table(pte) {
                return None;
            }
            table = self.table_index(ActivePaging::table_phys(pte)?)?;
        }
        Some((table, Self::index(raw, 0)))
    }

    fn find_leaf(&self, va: VirtAddr) -> Option<(usize, usize, u64)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let (table, entry) = self.leaf_location(raw)?;
        let pte = self.read_entry(table, entry);
        if !ActivePaging::is_valid(pte) {
            return None;
        }
        Some((table, entry, pte))
    }

    pub(super) fn frame_for_va(
        &self,
        va: VirtAddr,
        write: bool,
    ) -> Option<(Arc<FrameTracker>, usize)> {
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return None;
        }
        let (table, entry) = self.leaf_location(raw)?;
        let page_table = &self.tables[table];
        let _guard = page_table.lock.read();
        let pte = page_table.read_pte(entry);
        if !ActivePaging::is_valid(pte) || !ActivePaging::is_user(pte) {
            return None;
        }
        let need = if write {
            UserPerm::WRITE
        } else {
            UserPerm::READ
        };
        if !ActivePaging::pte_perm(pte).contains(need) {
            return None;
        }
        let meta = page_table.meta.as_ref()?.get(entry)?;
        let frame = meta.frame.as_ref()?.clone();
        Some((frame, raw & (PAGE_SIZE - 1)))
    }

    /// Maps a zeroed user page at `va`. If a user page already exists at
    /// `va`, its permissions are updated. Returns false on conflict or OOM.
    pub fn map_user_page(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.map_user_page_inner(va, perm, true)
    }

    /// Maps a zeroed user page without flushing the TLB. The caller must
    /// flush or switch to this address space before user access.
    pub fn map_user_page_no_flush(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.map_user_page_inner(va, perm, false)
    }

    fn map_user_page_inner(&mut self, va: UserAddr, perm: UserPerm, flush: bool) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        if let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(raw)) {
            if !ActivePaging::is_user(pte) {
                return false;
            }
            let updated = ActivePaging::replace_perm(pte, perm);
            self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
            if flush {
                flush_tlb();
            }
            return true;
        }
        let Some(table0) = self.ensure_leaf_table(raw) else {
            return false;
        };
        let Some(frame) = FrameTracker::alloc_zeroed(1) else {
            return false;
        };
        let phys = frame.phys_addr();
        let meta = PteMeta {
            frame: Some(Arc::new(frame)),
            writable: perm.contains(UserPerm::WRITE),
            cow: false,
            shared: false,
            dirty: false,
        };
        let pte = ActivePaging::encode_leaf(phys, perm);
        if !self.write_entry_meta(table0, Self::index(raw, 0), pte, meta) {
            return false;
        }
        if flush {
            flush_tlb();
        }
        true
    }

    /// Maps an already allocated frame as a true shared mapping.
    ///
    /// The frame stays writable in every process that maps or forks this address
    /// space; no copy-on-write break is performed. Returns false on overlap or
    /// page-table allocation failure.
    pub fn map_shared_frame(
        &mut self,
        va: UserAddr,
        perm: UserPerm,
        frame: Arc<FrameTracker>,
    ) -> bool {
        self.map_shared_page(va, perm, frame, false, true)
    }

    fn map_shared_page(
        &mut self,
        va: UserAddr,
        perm: UserPerm,
        frame: Arc<FrameTracker>,
        cow: bool,
        shared: bool,
    ) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT || self.find_leaf(VirtAddr::from_usize(raw)).is_some() {
            return false;
        }
        let Some(table0) = self.ensure_leaf_table(raw) else {
            return false;
        };
        let phys = frame.phys_addr();
        let meta = PteMeta {
            frame: Some(frame),
            writable: perm.contains(UserPerm::WRITE),
            cow,
            shared,
            dirty: false,
        };
        let mut pte = ActivePaging::encode_leaf(phys, perm);
        if cow {
            pte = ActivePaging::clear_write(pte);
        }
        self.write_entry_meta(table0, Self::index(raw, 0), pte, meta)
    }

    pub fn resolve_cow(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        let raw = va.as_usize();
        if raw >= USER_VA_LIMIT {
            return false;
        }
        let Some((table, entry)) = self.leaf_location(raw) else {
            return false;
        };
        let (pte, old_frame) = {
            let page_table = &self.tables[table];
            let _guard = page_table.lock.read();
            let pte = page_table.read_pte(entry);
            if !ActivePaging::is_valid(pte) || !ActivePaging::is_user(pte) {
                return false;
            }
            let Some(meta) = page_table.meta.as_ref().map(|meta| &meta[entry]) else {
                return false;
            };
            if !meta.writable {
                return false;
            }
            if !meta.cow {
                return ActivePaging::pte_perm(pte).contains(UserPerm::WRITE);
            }
            (pte, meta.frame.clone())
        };
        let Some(old_frame) = old_frame else {
            return false;
        };
        let Some(new_frame) = FrameTracker::alloc_zeroed(1) else {
            return false;
        };
        let old_phys = old_frame.phys_addr();
        let new_phys = new_frame.phys_addr();
        // SAFETY: the old frame is read-only while COW-shared, and the new
        // frame is private and not yet published.
        unsafe {
            core::ptr::copy_nonoverlapping(
                old_phys.as_usize() as *const u8,
                new_phys.as_usize() as *mut u8,
                PAGE_SIZE,
            );
        }
        let perm = ActivePaging::pte_perm(pte) | UserPerm::WRITE;
        let updated = ActivePaging::encode_leaf(new_phys, perm);
        let meta = PteMeta {
            frame: Some(Arc::new(new_frame)),
            writable: true,
            cow: false,
            shared: false,
            dirty: true,
        };
        if !self.write_entry_meta(table, entry, updated, meta) {
            return false;
        }
        flush_tlb();
        true
    }

    pub fn set_user_page_perm(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.set_user_page_perm_inner(va, perm, true)
    }

    /// Updates a user page's permissions without flushing the TLB. The caller
    /// must flush or switch to this address space before user access.
    pub fn set_user_page_perm_no_flush(&mut self, va: UserAddr, perm: UserPerm) -> bool {
        self.set_user_page_perm_inner(va, perm, false)
    }

    fn set_user_page_perm_inner(&mut self, va: UserAddr, perm: UserPerm, flush: bool) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if !ActivePaging::is_user(pte) {
            return false;
        }
        let updated = ActivePaging::replace_perm(pte, perm);
        self.update_entry_perm(table, entry, updated, perm.contains(UserPerm::WRITE));
        if flush {
            flush_tlb();
        }
        true
    }

    /// Removes a user mapping at `va`, releasing its backing frame.
    pub fn unmap_user_page(&mut self, va: UserAddr) -> bool {
        let va = va.align_down_4k();
        let Some((table, entry, pte)) = self.find_leaf(VirtAddr::from_usize(va.as_usize())) else {
            return false;
        };
        if !ActivePaging::is_user(pte) {
            return false;
        }
        if !self.write_entry_meta(table, entry, 0, PteMeta::default()) {
            return false;
        }
        flush_tlb();
        true
    }
}
