//! Test-only kernel entry that links the shared test suite.

#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub extern "C" fn kernel_main() -> ! {
    sparkle_kernel::logging::init();
    sparkle_kernel::mm::init();
    sparkle_tests::run_page_allocator();
    if !sparkle_tests::run_frame_lock_tests() {
        sparkle_kernel::hal::exit(1)
    }
    sparkle_tests::run_disk_tests(sparkle_kernel::fs::mount);
    sparkle_kernel::hal::exit(0)
}
