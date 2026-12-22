//! Kernel self-tests for the current milestone.

#[cfg(feature = "block-correctness")]
mod block;
#[cfg(not(feature = "block-correctness"))]
mod ext4;

pub fn run() {
    #[cfg(feature = "block-correctness")]
    block::run();
    #[cfg(not(feature = "block-correctness"))]
    ext4::run();
}
