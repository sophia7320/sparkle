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
    AddressSpace, PageTable, RootPageNumber, enter_user, enter_user_root_phys,
};

#[cfg(not(target_arch = "riscv64"))]
mod stub;
#[cfg(not(target_arch = "riscv64"))]
pub use stub::{AddressSpace, enter_user};
