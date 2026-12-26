//! Kernel-side launcher for the user-space init program.

/// Hands execution to `/init` after filesystem initialization.
pub fn run_init() {
    let _ = crate::fs::vfs::with_vfs(|vfs| {
        if vfs.is_dir("/tmp") {
            true
        } else {
            vfs.mkdir("/tmp")
        }
    });
    crate::task::process::start_init();
}
