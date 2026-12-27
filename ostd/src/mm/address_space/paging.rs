//! Architecture-neutral page-table encoding interface implemented by HAL backends.

use crate::mm::{AddressSpace, PhysAddr, UserPerm};

/// Architecture-specific page-table entry encoding and kernel mapping hooks.
pub(crate) trait PagingArch {
    /// Whether this target implements user page tables.
    const SUPPORTED: bool;
    /// Number of page-table levels from the root to the leaf table.
    const LEVELS: usize;

    /// Returns whether `pte` references a descendant page-table page.
    fn is_table(pte: u64) -> bool;
    /// Returns whether `pte` is a valid leaf entry.
    fn is_valid(pte: u64) -> bool;
    /// Returns whether `pte` is a leaf entry accessible from user mode.
    fn is_user(pte: u64) -> bool;
    /// Decodes the physical address referenced by a table entry.
    fn table_phys(pte: u64) -> Option<PhysAddr>;
    /// Encodes a descendant page-table page reference.
    fn encode_table(phys: PhysAddr) -> u64;
    /// Encodes a user leaf entry backed by `phys`.
    fn encode_leaf(phys: PhysAddr, perm: UserPerm) -> u64;
    /// Replaces the permission bits of an existing leaf entry.
    fn replace_perm(pte: u64, perm: UserPerm) -> u64;
    /// Decodes the permissions of a leaf entry.
    fn pte_perm(pte: u64) -> UserPerm;
    /// Clears the hardware write bit of a leaf entry.
    fn clear_write(pte: u64) -> u64;
    /// Maps architecture-required kernel identity ranges into a fresh space.
    fn map_kernel(_space: &mut AddressSpace) -> bool {
        true
    }
}
