//! Kernel-side launcher for the user-space init program.

const EMBEDDED_INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sparkle-init"));

/// Mounts the root filesystem and hands execution to `/init`.
pub fn run_init() {
    let Some(blk) = virtio::probe_block() else {
        log::warn!("init: no block device");
        return;
    };
    let filesystem = match crate::fs::mount(blk) {
        Ok(filesystem) => filesystem,
        Err(err) => {
            log::error!("init: ext4 mount failed: {err}");
            return;
        }
    };
    if let Err(err) = crate::fs::vfs::install_from_ext4(&filesystem) {
        log::error!("init: failed to import ext4 tree: {err}");
        return;
    }
    drop(filesystem);
    if crate::fs::vfs::with_vfs(|vfs| {
        if vfs.exists("/init") {
            return true;
        }
        vfs.create_file("/init")
            && vfs.write_at("/init", 0, EMBEDDED_INIT).is_some()
    }) != Some(true)
    {
        log::error!("init: failed to install /init");
        return;
    }
    crate::task::process::start_init();
}
