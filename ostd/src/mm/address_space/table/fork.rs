use alloc_crate::vec::Vec;

use crate::hal::flush_tlb;
use crate::hal::paging::Arch as ActivePaging;
use crate::mm::{PagingArch, UserPerm};

use super::page::{PteMeta, TablePage};
use super::{AddressSpace, ENTRIES_PER_TABLE};

impl AddressSpace {
    /// Creates a copy-on-write child address space.
    pub fn fork(&mut self) -> Option<Self> {
        let mut child = Self::new()?;
        self.fork_table(&mut child, 0, 0, ActivePaging::LEVELS - 1)?;
        flush_tlb();
        Some(child)
    }

    fn fork_table(
        &mut self,
        child: &mut Self,
        table: usize,
        child_table: usize,
        level: usize,
    ) -> Option<()> {
        if level == 0 {
            return self.fork_leaf_table(child, table, child_table);
        }
        let mut branches = Vec::new();
        {
            let parent_page = &self.tables[table];
            let _guard = parent_page.lock.read();
            let parent_phys = parent_page.phys_addr();
            for entry in 0..ENTRIES_PER_TABLE {
                let pte = TablePage::read_pte_at(parent_phys, entry);
                if !ActivePaging::is_table(pte) {
                    continue;
                }
                let Some(phys) = ActivePaging::table_phys(pte) else {
                    continue;
                };
                let Some(next_table) = self.table_index(phys) else {
                    continue;
                };
                branches.push((entry, next_table));
            }
        }
        for (entry, next_table) in branches {
            let child_next = child.ensure_child(child_table, entry)?;
            self.fork_table(child, next_table, child_next, level - 1)?;
        }
        Some(())
    }

    fn fork_leaf_table(
        &mut self,
        child: &mut Self,
        table: usize,
        child_table: usize,
    ) -> Option<()> {
        if self.tables[table].meta.is_none() {
            return Some(());
        }
        if !child.tables[child_table].ensure_meta() {
            return None;
        }
        let parent_phys = self.tables[table].phys_addr();
        let child_phys = child.tables[child_table].phys_addr();
        let parent_page = &mut self.tables[table];
        let child_page = &mut child.tables[child_table];
        let _parent_guard = parent_page.lock.write();
        let _child_guard = child_page.lock.write();
        let Some(parent_meta) = parent_page.meta.as_mut() else {
            return Some(());
        };
        let Some(child_meta) = child_page.meta.as_mut() else {
            return None;
        };
        for entry in 0..ENTRIES_PER_TABLE {
            let pte = TablePage::read_pte_at(parent_phys, entry);
            if !ActivePaging::is_valid(pte) || !ActivePaging::is_user(pte) {
                continue;
            }
            let meta = &mut parent_meta[entry];
            let Some(frame) = meta.frame.as_ref().cloned() else {
                continue;
            };
            let mut perm = ActivePaging::pte_perm(pte);
            if meta.writable {
                perm |= UserPerm::WRITE;
            } else {
                perm &= !UserPerm::WRITE;
            }
            let mut child_pte = ActivePaging::encode_leaf(frame.phys_addr(), perm);
            if meta.shared {
                child_meta[entry] = PteMeta {
                    frame: Some(frame),
                    writable: meta.writable,
                    cow: false,
                    shared: true,
                    dirty: false,
                };
            } else {
                child_pte = ActivePaging::clear_write(child_pte);
                let parent_pte = ActivePaging::clear_write(pte);
                if parent_pte != pte {
                    TablePage::write_pte_at(parent_phys, entry, parent_pte);
                }
                meta.cow = true;
                child_meta[entry] = PteMeta {
                    frame: Some(frame),
                    writable: meta.writable,
                    cow: true,
                    shared: false,
                    dirty: false,
                };
            }
            TablePage::write_pte_at(child_phys, entry, child_pte);
        }
        Some(())
    }
}
