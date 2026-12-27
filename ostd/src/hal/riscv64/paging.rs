//! riscv64 Sv39 page-table encoding and kernel identity mapping.

use crate::mm::{AddressSpace, PAGE_SIZE, PagingArch, PhysAddr, UserPerm};

use super::{kernel_identity_range, mmio_identity_range};

const PTE_V: u64 = 1 << 0;
const PTE_R: u64 = 1 << 1;
const PTE_W: u64 = 1 << 2;
const PTE_X: u64 = 1 << 3;
const PTE_U: u64 = 1 << 4;
const PTE_A: u64 = 1 << 6;
const PTE_D: u64 = 1 << 7;
const PTE_FLAGS: u64 = PTE_V | PTE_R | PTE_W | PTE_X | PTE_A | PTE_D;

pub(crate) const SATP_MODE_SV39: usize = 8;

pub(crate) struct Arch;

impl PagingArch for Arch {
    const SUPPORTED: bool = true;
    const LEVELS: usize = 3;

    fn is_table(pte: u64) -> bool {
        pte & PTE_V != 0 && pte & (PTE_R | PTE_W | PTE_X) == 0
    }

    fn is_valid(pte: u64) -> bool {
        pte & PTE_V != 0
    }

    fn is_user(pte: u64) -> bool {
        pte & PTE_U != 0
    }

    fn table_phys(pte: u64) -> Option<PhysAddr> {
        pte_phys(pte)
    }

    fn encode_table(phys: PhysAddr) -> u64 {
        ((phys.as_usize() as u64) >> 12) << 10 | PTE_V
    }

    fn encode_leaf(phys: PhysAddr, perm: UserPerm) -> u64 {
        ((phys.as_usize() as u64) >> 12) << 10 | user_flags(perm)
    }

    fn replace_perm(pte: u64, perm: UserPerm) -> u64 {
        (pte & !(PTE_R | PTE_W | PTE_X)) | user_flags(perm)
    }

    fn pte_perm(pte: u64) -> UserPerm {
        pte_to_perm(pte)
    }

    fn clear_write(pte: u64) -> u64 {
        pte & !PTE_W
    }

    fn map_kernel(space: &mut AddressSpace) -> bool {
        let (ram_start, ram_end) = kernel_identity_range();
        let mut addr = ram_start.as_usize();
        let ram_end = ram_end.as_usize();
        while addr < ram_end {
            let vpn2 = (addr >> 30) & 0x1ff;
            let vpn1 = (addr >> 21) & 0x1ff;
            let Some(table1) = space.ensure_child(0, vpn2) else {
                return false;
            };
            if space.read_entry(table1, vpn1) & PTE_V != 0 {
                return false;
            }
            let pte = ((addr as u64) >> 12) << 10 | PTE_FLAGS;
            space.write_entry(table1, vpn1, pte);
            addr += 2 * 1024 * 1024;
        }
        let (mmio_start, mmio_end) = mmio_identity_range();
        let mut addr = mmio_start.as_usize();
        let mmio_end = mmio_end.as_usize();
        while addr < mmio_end {
            let vpn2 = (addr >> 30) & 0x1ff;
            let vpn1 = (addr >> 21) & 0x1ff;
            let vpn0 = (addr >> 12) & 0x1ff;
            let Some(table1) = space.ensure_child(0, vpn2) else {
                return false;
            };
            let Some(table0) = space.ensure_child(table1, vpn1) else {
                return false;
            };
            if space.read_entry(table0, vpn0) & PTE_V != 0 {
                return false;
            }
            let pte = ((addr as u64) >> 12) << 10 | PTE_FLAGS;
            space.write_entry(table0, vpn0, pte);
            addr += PAGE_SIZE;
        }
        true
    }
}

fn pte_to_perm(pte: u64) -> UserPerm {
    let mut perm = UserPerm::empty();
    if pte & PTE_R != 0 {
        perm |= UserPerm::READ;
    }
    if pte & PTE_W != 0 {
        perm |= UserPerm::WRITE;
    }
    if pte & PTE_X != 0 {
        perm |= UserPerm::EXEC;
    }
    perm
}

fn pte_phys(pte: u64) -> Option<PhysAddr> {
    let pa = (((pte >> 10) & 0x0000_0fff_ffff_ffff) as usize) << 12;
    if pa == 0 {
        None
    } else {
        Some(PhysAddr::from_usize(pa))
    }
}

fn user_flags(perm: UserPerm) -> u64 {
    let mut flags = PTE_V | PTE_U | PTE_A | PTE_D;
    if perm.contains(UserPerm::READ) {
        flags |= PTE_R;
    }
    if perm.contains(UserPerm::WRITE) {
        flags |= PTE_R | PTE_W;
    }
    if perm.contains(UserPerm::EXEC) {
        flags |= PTE_X;
    }
    flags
}
