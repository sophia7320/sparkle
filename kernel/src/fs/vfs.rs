//! Virtual filesystem interface and global mount point.
//!
//! Concrete filesystems implement [`Vfs`]. The active implementation is
//! installed at boot and accessed through [`with_vfs`].

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use ostd::sync::Mutex;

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
pub trait Vfs: Send {
    fn exists(&self, path: &str) -> bool;
    fn is_dir(&self, path: &str) -> bool;
    fn metadata(&self, path: &str) -> Option<FileMeta>;
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    fn create_file(&mut self, path: &str) -> bool;
    fn mkdir(&mut self, path: &str) -> bool;
    fn unlink(&mut self, path: &str) -> Option<(Vec<u8>, FileMeta)>;
    fn rename(&mut self, _old: &str, _new: &str) -> bool {
        false
    }
    fn remove_dir(&mut self, _path: &str) -> bool {
        false
    }
    fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize>;
    fn truncate(&mut self, _path: &str, _len: usize) -> bool {
        false
    }
    /// Updates timestamps; `None` leaves that timestamp unchanged.
    fn set_times(
        &mut self,
        _path: &str,
        _atime: Option<TimeSpec>,
        _mtime: Option<TimeSpec>,
    ) -> bool {
        false
    }
    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize>;
    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>>;
    fn create_pipe(&mut self) -> usize;
    fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize>;
    fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize>;
    /// Queries buffered data and free capacity without consuming bytes.
    ///
    /// Returns `None` when pipe `id` does not exist.
    fn pipe_poll(&self, id: usize) -> Option<PipePoll>;
}

static VFS: spin::Lazy<Mutex<Option<Box<dyn Vfs>>>> = spin::Lazy::new(|| Mutex::new(None));

pub fn normalize(cwd: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        parts.extend(cwd.split('/').filter(|part| !part.is_empty()));
    }
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            value => parts.push(value),
        }
    }
    let mut result = String::from("/");
    for (index, component) in parts.iter().enumerate() {
        if index != 0 {
            result.push('/');
        }
        result.push_str(component);
    }
    result
}

/// Installs the active filesystem implementation.
pub fn install(vfs: Box<dyn Vfs>) {
    *VFS.lock() = Some(vfs);
}

/// Runs `f` for the global VFS.
pub fn with_vfs<R>(f: impl FnOnce(&mut dyn Vfs) -> R) -> Option<R> {
    let mut guard = VFS.lock();
    let vfs = guard.as_mut()?;
    Some(f(vfs.as_mut()))
}
