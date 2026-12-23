//! Linked-in kernel main flow.

#[unsafe(no_mangle)]
pub extern "C" fn main() {
    #[cfg(feature = "user-smoke")]
    {
        sparkle_tests::run_page_allocator();
        crate::task::run_init();
    }
    #[cfg(all(feature = "selftest", not(feature = "user-smoke")))]
    {
        sparkle_tests::run_page_allocator();
        #[cfg(feature = "block-correctness")]
        sparkle_tests::run_block_correctness();
        #[cfg(not(feature = "block-correctness"))]
        sparkle_tests::run_ext4_smoke(crate::fs::mount);
    }
    #[cfg(all(target_arch = "riscv64", not(any(feature = "user-smoke", feature = "selftest"))))]
    {
        crate::task::run_init();
    }
}
