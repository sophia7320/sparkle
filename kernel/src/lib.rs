//! sparkle kernel library.

#![no_std]

extern crate alloc;

pub mod fs;
pub mod hal;
pub mod logging;
pub mod mm;
mod panic;
mod sync;
mod syscall;
pub mod task;
#[cfg(target_arch = "riscv64")]
mod trap;
