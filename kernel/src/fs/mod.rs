//! Filesystem subsystem.

#[allow(dead_code)]
mod ext4;

#[allow(unused_imports)]
pub use ext4::mount;

pub mod api;

#[cfg(target_arch = "riscv64")]
pub mod mem;
#[cfg(target_arch = "riscv64")]
pub mod vfs;

#[cfg(target_arch = "riscv64")]
const EMBEDDED_INIT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sparkle-init"));

/// Mounts the root filesystem and installs the embedded `/init` when absent.
#[cfg(target_arch = "riscv64")]
pub fn init() {
    let Some(blk) = ostd::driver::probe_block() else {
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
    if let Err(err) = mem::install_from_ext4(&filesystem) {
        log::error!("fs: failed to import ext4 tree: {err}");
        return;
    }
    drop(filesystem);
    if !vfs::with_vfs(|vfs| {
        vfs.exists("/init")
            || (vfs.create_file("/init")
                && vfs.write_at("/init", 0, EMBEDDED_INIT).is_some())
    })
    .unwrap_or(false)
    {
        log::error!("fs: failed to install /init");
    }
}
