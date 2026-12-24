//! Architecture-neutral user-mode entry wrappers.

use crate::hal;
use crate::mm::{AddressSpace, PhysAddr, UserAddr};

/// Switches to U-mode at `entry` with a user stack at `stack_top`.
pub fn enter_user(space: &AddressSpace, entry: UserAddr, stack_top: UserAddr) -> ! {
    hal::enter_user_root(space.root_phys_addr(), entry, stack_top)
}

/// Switches to U-mode with an already-prepared active address space.
pub fn enter_user_root_phys(
    root_phys_addr: PhysAddr,
    entry: UserAddr,
    stack_top: UserAddr,
) -> ! {
    hal::enter_user_root(root_phys_addr, entry, stack_top)
}
