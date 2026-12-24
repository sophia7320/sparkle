//! Normal kernel entry point.

#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> ! {
    sparkle_kernel::logging::init();
    sparkle_kernel::mm::init();
    if sparkle_kernel::hal::USER_MODE_SUPPORTED {
        sparkle_kernel::fs::init();
        sparkle_kernel::task::run_init();
    }
    sparkle_kernel::hal::exit(0)
}
