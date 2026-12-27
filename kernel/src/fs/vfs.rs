//! Virtual filesystem interface and global mount point.
//!
//! Concrete filesystems implement [`Vfs`]. The active implementation is
//! installed at boot and accessed through [`with_vfs`].

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeSpec {
    pub sec: i64,
    pub nsec: i64,
}

impl TimeSpec {
    /// Current wall time as seconds and nanoseconds.
    pub fn now() -> Self {
        let us = crate::hal::current_time_us();
        Self {
            sec: (us / 1_000_000) as i64,
            nsec: ((us % 1_000_000) * 1_000) as i64,
        }
    }
}

#[derive(Clone, Copy)]
pub struct FileMeta {
    pub inode: u64,
    pub size: u64,
    pub mode: u32,
    pub nlink: u32,
    pub atime: TimeSpec,
    pub mtime: TimeSpec,
    pub ctime: TimeSpec,
}

/// Non-consuming readiness snapshot for a pipe.
#[derive(Clone, Copy)]
pub struct PipePoll {
    /// Whether the pipe holds at least one buffered byte.
    pub readable: bool,
    /// Whether the pipe has free capacity for at least one byte.
    pub writable: bool,
}

/// Filesystem operations exposed to the kernel.
pub trait Vfs: Send + Sync {
    fn exists(&self, path: &str) -> bool;
    fn is_dir(&self, path: &str) -> bool;
    fn metadata(&self, path: &str) -> Option<FileMeta>;
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    fn create_file(&self, path: &str) -> bool;
    fn mkdir(&self, path: &str) -> bool;
    fn unlink(&self, path: &str) -> Option<(Vec<u8>, FileMeta)>;
    fn rename(&self, _old: &str, _new: &str) -> bool {
        false
    }
    fn remove_dir(&self, _path: &str) -> bool {
        false
    }
    fn write_at(&self, path: &str, offset: usize, data: &[u8]) -> Option<usize>;
    fn truncate(&self, _path: &str, _len: usize) -> bool {
        false
    }
    /// Updates timestamps; `None` leaves that timestamp unchanged.
    fn set_times(&self, _path: &str, _atime: Option<TimeSpec>, _mtime: Option<TimeSpec>) -> bool {
        false
    }
    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize>;
    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>>;
    fn create_pipe(&self) -> usize;
    fn pipe_write(&self, id: usize, data: &[u8]) -> Option<usize>;
    fn pipe_read(&self, id: usize, out: &mut [u8]) -> Option<usize>;
    /// Queries buffered data and free capacity without consuming bytes.
    ///
    /// Returns `None` when pipe `id` does not exist.
    fn pipe_poll(&self, id: usize) -> Option<PipePoll>;
}

static VFS: spin::Once<Box<dyn Vfs>> = spin::Once::new();

pub fn normalize(cwd: &str, path: &str) -> String {
    fn apply(result: &mut String, path: &str) {
        for component in path.split('/') {
            match component {
                "" | "." => {}
                ".." => {
                    if result.len() > 1 {
                        let last = result.rfind('/').unwrap_or(0);
                        result.truncate(if last == 0 { 1 } else { last });
                    }
                }
                value => {
                    if result.len() > 1 {
                        result.push('/');
                    }
                    result.push_str(value);
                }
            }
        }
    }

    let mut result = String::with_capacity(cwd.len() + path.len() + 1);
    result.push('/');
    if !path.starts_with('/') {
        apply(&mut result, cwd);
    }
    apply(&mut result, path);
    result
}

/// Installs the active filesystem implementation.
pub fn install(vfs: Box<dyn Vfs>) {
    let _ = VFS.call_once(|| vfs);
}

/// Runs `f` for the installed VFS.
pub fn with_vfs<R>(f: impl FnOnce(&dyn Vfs) -> R) -> Option<R> {
    VFS.get().map(|vfs| f(vfs.as_ref()))
}
