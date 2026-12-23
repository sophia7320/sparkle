//! Linked-in kernel main flow.

#[unsafe(no_mangle)]
pub extern "C" fn main() {
    #[cfg(all(feature = "basic-test", target_arch = "riscv64"))]
    {
        crate::task::run_basic_suite();
    }
    #[cfg(all(feature = "basic-test", not(target_arch = "riscv64")))]
    {
        crate::hal::exit(0);
    }
    #[cfg(all(feature = "user-smoke", not(feature = "basic-test")))]
    {
        sparkle_tests::run_page_allocator();
        crate::task::run_user_test();
    }
    #[cfg(all(feature = "selftest", not(feature = "user-smoke"), not(feature = "basic-test")))]
    {
        sparkle_tests::run_page_allocator();
        #[cfg(feature = "block-correctness")]
        sparkle_tests::run_block_correctness();
        #[cfg(not(feature = "block-correctness"))]
        sparkle_tests::run_ext4_smoke(crate::fs::mount);
    }
}
