//! Normal kernel entry point.

#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> ! {
    sparkle_kernel::logging::init();
    sparkle_kernel::mm::init();
    #[cfg(target_arch = "riscv64")]
    {
        sparkle_kernel::fs::init();
        sparkle_kernel::task::run_init();
    }
    sparkle_kernel::hal::exit(0)
}
