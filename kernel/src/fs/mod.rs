//! Filesystem subsystem.

#[allow(dead_code)]
mod ext4;

#[allow(unused_imports)]
pub use ext4::mount;

pub mod api;
pub mod fd;

pub mod fs_impls;
pub mod vfs;

const EMBEDDED_INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sparkle-init"));

/// Mounts the root filesystem and installs the embedded `/init` when absent.
pub fn init() {
    let Some(blk) = crate::driver::probe_block() else {
        log::warn!("fs: no block device");
        return;
    };
    let filesystem = match mount(blk) {
        Ok(filesystem) => filesystem,
        Err(err) => {
            log::error!("fs: ext4 mount failed: {err}");
            return;
        }
    };
    fs_impls::root::install_from_ext4(filesystem);
    if !vfs::with_vfs(|vfs| vfs.exists("/tmp") || vfs.mkdir("/tmp")).unwrap_or(false) {
        log::warn!("fs: failed to create /tmp");
    }
    if !vfs::with_vfs(|vfs| {
        vfs.exists("/init")
            || (vfs.create_file("/init") && vfs.write_at("/init", 0, EMBEDDED_INIT).is_some())
    })
    .unwrap_or(false)
    {
        log::error!("fs: failed to install /init");
    }
}
