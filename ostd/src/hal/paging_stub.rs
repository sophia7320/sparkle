//! Paging backend stub for targets without a page-table implementation.

use crate::mm::{PagingArch, PhysAddr, UserPerm};

pub(crate) struct Arch;

impl PagingArch for Arch {
    const SUPPORTED: bool = false;
    const LEVELS: usize = 1;

    fn is_table(_pte: u64) -> bool {
        false
    }

    fn is_valid(_pte: u64) -> bool {
        false
    }

    fn is_user(_pte: u64) -> bool {
        false
    }

    fn table_phys(_pte: u64) -> Option<PhysAddr> {
        None
    }

    fn encode_table(_phys: PhysAddr) -> u64 {
        0
    }

    fn encode_leaf(_phys: PhysAddr, _perm: UserPerm) -> u64 {
        0
    }

    fn replace_perm(pte: u64, _perm: UserPerm) -> u64 {
        pte
    }

    fn pte_perm(_pte: u64) -> UserPerm {
        UserPerm::empty()
    }

    fn clear_write(pte: u64) -> u64 {
        pte
    }
}
