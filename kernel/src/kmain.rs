//! Linked-in kernel main flow.

#[unsafe(no_mangle)]
pub extern "C" fn main() {
    #[cfg(feature = "selftest")]
    {
        sparkle_tests::run_page_allocator();
        #[cfg(feature = "block-correctness")]
        sparkle_tests::run_block_correctness();
        #[cfg(not(feature = "block-correctness"))]
        sparkle_tests::run_ext4_smoke(crate::fs::mount);
    }
}
