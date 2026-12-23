//! Virtual address spaces and user-memory access.
//!
//! Address-space implementations are architecture-specific and stay inside
//! `ostd`, so kernel subsystems can construct and manipulate them using safe
//! APIs.

#[cfg(target_arch = "riscv64")]
mod table;
#[cfg(target_arch = "riscv64")]
pub use crate::hal::TrapFrame;
#[cfg(target_arch = "riscv64")]
pub use table::{
    AddressSpace, PageTable, RootPageNumber, USER_PERM_EXEC, USER_PERM_READ, USER_PERM_WRITE,
    copy_from_user, copy_to_user, enter_user, enter_user_root_phys,
};

#[cfg(not(target_arch = "riscv64"))]
mod stub;
#[cfg(not(target_arch = "riscv64"))]
pub use stub::{
    AddressSpace, USER_PERM_EXEC, USER_PERM_READ, USER_PERM_WRITE, copy_from_user,
    copy_to_user, enter_user,
};
