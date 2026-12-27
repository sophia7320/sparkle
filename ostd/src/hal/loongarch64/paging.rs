//! LoongArch64 four-level page-table encoding.

use crate::mm::{PagingArch, PhysAddr, UserPerm};

const PTE_V: u64 = 1 << 0;
const PTE_D: u64 = 1 << 1;
const PTE_PLVL: u64 = 1 << 2;
const PTE_PLVH: u64 = 1 << 3;
const PTE_MATL: u64 = 1 << 4;
const PTE_NR: u64 = 1 << 61;
const PTE_NX: u64 = 1 << 62;
const PTE_PHYS_MASK: u64 = 0x0000_ffff_ffff_f000;

pub(crate) struct Arch;

impl PagingArch for Arch {
    const SUPPORTED: bool = true;
    const LEVELS: usize = 4;

    fn is_table(pte: u64) -> bool {
        pte != 0 && pte & !PTE_PHYS_MASK == 0
    }

    fn is_valid(pte: u64) -> bool {
        pte & PTE_V != 0
    }

    fn is_user(pte: u64) -> bool {
        pte & (PTE_PLVL | PTE_PLVH) == (PTE_PLVL | PTE_PLVH)
    }

    fn table_phys(pte: u64) -> Option<PhysAddr> {
        let pa = (pte & PTE_PHYS_MASK) as usize;
        if pa == 0 {
            None
        } else {
            Some(PhysAddr::from_usize(pa))
        }
    }

    fn encode_table(phys: PhysAddr) -> u64 {
        (phys.as_usize() as u64) & PTE_PHYS_MASK
    }

    fn encode_leaf(phys: PhysAddr, perm: UserPerm) -> u64 {
        ((phys.as_usize() as u64) & PTE_PHYS_MASK) | user_flags(perm)
    }

    fn replace_perm(pte: u64, perm: UserPerm) -> u64 {
        (pte & PTE_PHYS_MASK) | user_flags(perm)
    }

    fn pte_perm(pte: u64) -> UserPerm {
        pte_to_perm(pte)
    }

    fn clear_write(pte: u64) -> u64 {
        pte & !PTE_D
    }
}

fn pte_to_perm(pte: u64) -> UserPerm {
    let mut perm = UserPerm::empty();
    if pte & PTE_NR == 0 {
        perm |= UserPerm::READ;
    }
    if pte & PTE_D != 0 {
        perm |= UserPerm::WRITE;
    }
    if pte & PTE_NX == 0 {
        perm |= UserPerm::EXEC;
    }
    perm
}

fn user_flags(perm: UserPerm) -> u64 {
    let mut flags = PTE_V | PTE_PLVL | PTE_PLVH | PTE_MATL;
    if !perm.contains(UserPerm::READ) && !perm.contains(UserPerm::WRITE) {
        flags |= PTE_NR;
    }
    if !perm.contains(UserPerm::EXEC) {
        flags |= PTE_NX;
    }
    if perm.contains(UserPerm::WRITE) {
        flags |= PTE_D;
    }
    flags
}
