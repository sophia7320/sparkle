//! Kernel-side launcher for the user-space init program.

/// Hands execution to `/init` after filesystem initialization.
pub fn run_init() {
    crate::task::process::start_init();
}
