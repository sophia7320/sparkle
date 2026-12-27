//! Virtual memory area bookkeeping and address-placement helpers.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use ostd::mm::{AddressSpace, MemoryAddr, PAGE_SIZE, UserAddr, UserPerm};

const MMAP_BASE: UserAddr = UserAddr::from_usize(0x0000_0000_4000_0000);

pub(super) fn unmap_mapped_pages(space: &mut AddressSpace, start: usize, end: usize) {
    let mut page = start;
    while page < end {
        space.unmap_user_page(UserAddr::from_usize(page));
        let Some(next) = page.checked_add(PAGE_SIZE) else {
            break;
        };
        page = next;
    }
}

fn next_mmap_addr(base: UserAddr, total: usize) -> Option<UserAddr> {
    let mut start = align_up_page(base)?.as_usize();
    let (kernel_start, kernel_end) = ostd::hal::kernel_identity_range();
    let kernel_start = kernel_start.as_usize();
    let kernel_end = kernel_end.as_usize();
    if start < kernel_end && start.checked_add(total)? > kernel_start {
        start = align_up_page(UserAddr::from_usize(kernel_end))?.as_usize();
    }
    let end = start.checked_add(total)?;
    if end > ostd::hal::USER_VA_LIMIT {
        return None;
    }
    Some(UserAddr::from_usize(start))
}

pub(super) fn allocate_mmap_addr(mm: &MmState, total: usize) -> Option<UserAddr> {
    let mut candidate = mm.mmap_next;
    loop {
        let start = next_mmap_addr(candidate, total)?;
        let end = start.checked_add(total)?;
        if !mm.overlaps(start.as_usize(), end.as_usize()) {
            return Some(start);
        }
        candidate = UserAddr::from_usize(end.as_usize());
    }
}

pub(super) fn overlaps_kernel_identity(start: usize, end: usize) -> bool {
    let (kernel_start, kernel_end) = ostd::hal::kernel_identity_range();
    start < kernel_end.as_usize() && end > kernel_start.as_usize()
}

#[derive(Clone)]
pub(super) struct LazyVma {
    pub(super) end: usize,
    pub(super) perm: UserPerm,
}

#[derive(Clone)]
pub(super) struct MmState {
    pub(super) brk_start: UserAddr,
    pub(super) brk: UserAddr,
    pub(super) mmap_next: UserAddr,
    pub(super) vmas: BTreeMap<usize, LazyVma>,
    pub(super) resident: BTreeSet<usize>,
    pub(super) shm_regions: BTreeMap<usize, usize>,
}

impl MmState {
    pub(super) fn new(brk_start: UserAddr) -> Self {
        Self {
            brk_start,
            brk: brk_start,
            mmap_next: MMAP_BASE,
            vmas: BTreeMap::new(),
            resident: BTreeSet::new(),
            shm_regions: BTreeMap::new(),
        }
    }

    fn vma_perm(&self, page: usize) -> Option<UserPerm> {
        self.vmas
            .range(..=page)
            .next_back()
            .and_then(|(_, vma)| (page < vma.end).then_some(vma.perm))
    }

    pub(super) fn remove_vmas_range(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let keys: Vec<usize> = self
            .vmas
            .range(..end)
            .filter_map(|(&key, vma)| (vma.end > start).then_some(key))
            .collect();
        for key in keys {
            let Some(vma) = self.vmas.remove(&key) else {
                continue;
            };
            if key < start {
                self.vmas.insert(key, LazyVma {
                    end: start,
                    perm: vma.perm,
                });
            }
            if vma.end > end {
                self.vmas.insert(end, LazyVma {
                    end: vma.end,
                    perm: vma.perm,
                });
            }
        }
    }

    fn set_vma_perms(&mut self, start: usize, end: usize, perm: UserPerm) {
        if start >= end {
            return;
        }
        let keys: Vec<usize> = self
            .vmas
            .range(..end)
            .filter_map(|(&key, vma)| (vma.end > start).then_some(key))
            .collect();
        for key in keys {
            let Some(vma) = self.vmas.remove(&key) else {
                continue;
            };
            if key < start {
                self.vmas.insert(key, LazyVma {
                    end: start,
                    perm: vma.perm,
                });
            }
            let overlap_start = key.max(start);
            let overlap_end = vma.end.min(end);
            if overlap_start < overlap_end {
                self.vmas.insert(overlap_start, LazyVma {
                    end: overlap_end,
                    perm,
                });
            }
            if vma.end > end {
                self.vmas.insert(end, LazyVma {
                    end: vma.end,
                    perm: vma.perm,
                });
            }
        }
    }

    pub(super) fn overlaps(&self, start: usize, end: usize) -> bool {
        self.vmas
            .range(..end)
            .any(|(&key, vma)| key.max(start) < end && vma.end > start)
    }

    pub(super) fn map_lazy_page(
        &mut self,
        space: &mut AddressSpace,
        page: usize,
        need: Option<UserPerm>,
    ) -> bool {
        if self.resident.contains(&page) {
            return false;
        }
        let Some(perm) = self.vma_perm(page) else {
            return false;
        };
        if perm.is_empty() {
            return false;
        }
        if let Some(need) = need {
            let allowed = if need == UserPerm::READ {
                perm.contains(UserPerm::READ) || perm.contains(UserPerm::WRITE)
            } else {
                perm.contains(need)
            };
            if !allowed {
                return false;
            }
        }
        if !space.map_user_page(UserAddr::from_usize(page), perm) {
            return false;
        }
        self.resident.insert(page);
        true
    }

    pub(super) fn map_lazy_range(
        &mut self,
        space: &mut AddressSpace,
        addr: UserAddr,
        len: usize,
        need: UserPerm,
    ) -> bool {
        if len == 0 {
            return true;
        }
        let start = addr.as_usize();
        let Some(end) = start.checked_add(len) else {
            return false;
        };
        let mut page = start & !(PAGE_SIZE - 1);
        while page < end {
            if !self.resident.contains(&page) && self.vma_perm(page).is_some() {
                if !self.map_lazy_page(space, page, Some(need)) {
                    return false;
                }
            }
            let Some(next) = page.checked_add(PAGE_SIZE) else {
                return false;
            };
            page = next;
        }
        true
    }

    pub(super) fn unmap_range(&mut self, space: &mut AddressSpace, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let shm: Vec<(usize, usize)> = self
            .shm_regions
            .range(..end)
            .filter_map(|(&rstart, &rend)| {
                (rend > start).then_some((rstart.max(start), rend.min(end)))
            })
            .collect();
        for (shm_start, shm_end) in shm {
            unmap_mapped_pages(space, shm_start, shm_end);
        }
        let resident: Vec<usize> = self.resident.range(start..end).copied().collect();
        for page in resident {
            space.unmap_user_page(UserAddr::from_usize(page));
            self.resident.remove(&page);
        }
        let gaps = gaps_in(&self.vmas, start, end);
        for (gap_start, gap_end) in gaps {
            let mut page = gap_start & !(PAGE_SIZE - 1);
            while page < gap_end {
                space.unmap_user_page(UserAddr::from_usize(page));
                let Some(next) = page.checked_add(PAGE_SIZE) else {
                    break;
                };
                page = next;
            }
        }
        self.remove_vmas_range(start, end);
    }

    pub(super) fn mprotect_range(
        &mut self,
        space: &mut AddressSpace,
        start: usize,
        end: usize,
        perm: UserPerm,
    ) -> bool {
        let gaps = gaps_in(&self.vmas, start, end);
        self.set_vma_perms(start, end, perm);
        let resident: Vec<usize> = self.resident.range(start..end).copied().collect();
        for page in resident {
            if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                return false;
            }
        }
        for (gap_start, gap_end) in gaps {
            let mut page = gap_start & !(PAGE_SIZE - 1);
            while page < gap_end {
                if !space.set_user_page_perm(UserAddr::from_usize(page), perm) {
                    return false;
                }
                let Some(next) = page.checked_add(PAGE_SIZE) else {
                    return false;
                };
                page = next;
            }
        }
        true
    }
}

fn gaps_in(vmas: &BTreeMap<usize, LazyVma>, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut gaps = Vec::new();
    let mut cursor = start;
    for (&vma_start, vma) in vmas.range(..end) {
        if vma.end <= start {
            continue;
        }
        let overlap_start = vma_start.max(start);
        if overlap_start > cursor {
            gaps.push((cursor, overlap_start.min(end)));
        }
        cursor = cursor.max(vma.end.min(end));
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        gaps.push((cursor, end));
    }
    gaps
}

pub(super) fn align_up_page(addr: UserAddr) -> Option<UserAddr> {
    let aligned = addr.as_usize().checked_add(PAGE_SIZE - 1)? & !(PAGE_SIZE - 1);
    Some(UserAddr::from_usize(aligned))
}
