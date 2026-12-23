//! Kernel initialization entry and handoff to the linked-in `main`.

#![no_std]
#![no_main]

extern crate alloc;

mod fs;
mod hal;
mod kmain;
mod logging;
mod mm;
mod panic;
mod sync;
mod syscall;
mod task;
#[cfg(target_arch = "riscv64")]
mod trap;

unsafe extern "C" {
    fn main();
}

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> ! {
    logging::init();
    mm::init();
    unsafe { main() };
    hal::exit(0)
}
