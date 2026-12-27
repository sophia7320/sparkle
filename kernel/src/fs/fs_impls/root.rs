//! Composite root filesystem dispatching `/proc` and `/dev` subtrees.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::fs::fs_impls::devfs::DevFs;
use crate::fs::fs_impls::mem::MemVfs;
use crate::fs::fs_impls::overlay::Ext4Overlay;
use crate::fs::fs_impls::procfs::ProcFs;
use crate::fs::vfs::{FileMeta, PipePoll, TimeSpec, Vfs, install};

enum Route {
    Proc,
    Dev,
    Shm,
    Root,
}

fn route(path: &str) -> Route {
    if path == "/proc" || path.starts_with("/proc/") {
        Route::Proc
    } else if path == "/dev/shm" || path.starts_with("/dev/shm/") {
        Route::Shm
    } else if path == "/dev" || path.starts_with("/dev/") {
        Route::Dev
    } else {
        Route::Root
    }
}

pub struct RootFs {
    root: Ext4Overlay,
    procfs: ProcFs,
    devfs: DevFs,
    shm: MemVfs,
}

impl RootFs {
    pub fn new(root: Ext4Overlay) -> Self {
        let mut shm = MemVfs::new();
        shm.mkdir("/shm");
        Self {
            root,
            procfs: ProcFs,
            devfs: DevFs,
            shm,
        }
    }

    fn root_path(&self, path: &str) -> String {
        self.root.resolve_path(path)
    }

    fn shm_path(path: &str) -> String {
        if path == "/dev/shm" {
            String::from("/shm")
        } else {
            format!("/shm/{}", &path["/dev/shm/".len()..])
        }
    }
}

impl Vfs for RootFs {
    fn exists(&self, path: &str) -> bool {
        if path == "/" {
            return true;
        }
        match route(path) {
            Route::Proc => self.procfs.exists(path),
            Route::Dev => self.devfs.exists(path),
            Route::Shm => self.shm.exists(&Self::shm_path(path)),
            Route::Root => self.root.exists(&self.root_path(path)),
        }
    }

    fn is_dir(&self, path: &str) -> bool {
        if path == "/" {
            return true;
        }
        match route(path) {
            Route::Proc => self.procfs.is_dir(path),
            Route::Dev => self.devfs.is_dir(path),
            Route::Shm => self.shm.is_dir(&Self::shm_path(path)),
            Route::Root => self.root.is_dir(&self.root_path(path)),
        }
    }

    fn metadata(&self, path: &str) -> Option<FileMeta> {
        match route(path) {
            Route::Proc => self.procfs.metadata(path),
            Route::Dev => self.devfs.metadata(path),
            Route::Shm => self.shm.metadata(&Self::shm_path(path)),
            Route::Root => self.root.metadata(&self.root_path(path)),
        }
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        match route(path) {
            Route::Proc => self.procfs.read_file(path),
            Route::Dev => self.devfs.read_file(path),
            Route::Shm => self.shm.read_file(&Self::shm_path(path)),
            Route::Root => self.root.read_file(&self.root_path(path)),
        }
    }

    fn create_file(&mut self, path: &str) -> bool {
        match route(path) {
            Route::Proc | Route::Dev => false,
            Route::Shm => self.shm.create_file(&Self::shm_path(path)),
            Route::Root => self.root.create_file(&self.root_path(path)),
        }
    }

    fn mkdir(&mut self, path: &str) -> bool {
        match route(path) {
            Route::Proc | Route::Dev => false,
            Route::Shm => self.shm.mkdir(&Self::shm_path(path)),
            Route::Root => self.root.mkdir(&self.root_path(path)),
        }
    }

    fn unlink(&mut self, path: &str) -> Option<(Vec<u8>, FileMeta)> {
        match route(path) {
            Route::Proc | Route::Dev => None,
            Route::Shm => self.shm.unlink(&Self::shm_path(path)),
            Route::Root => self.root.unlink(&self.root.resolve_parent_path(path)),
        }
    }

    fn remove_dir(&mut self, path: &str) -> bool {
        match route(path) {
            Route::Proc | Route::Dev => false,
            Route::Shm => self.shm.remove_dir(&Self::shm_path(path)),
            Route::Root => self.root.remove_dir(&self.root.resolve_parent_path(path)),
        }
    }

    fn rename(&mut self, old: &str, new: &str) -> bool {
        let old_is_shm = matches!(route(old), Route::Shm);
        let new_is_shm = matches!(route(new), Route::Shm);
        if old_is_shm || new_is_shm {
            return if old_is_shm && new_is_shm {
                self.shm.rename(&Self::shm_path(old), &Self::shm_path(new))
            } else {
                false
            };
        }
        if matches!(route(old), Route::Proc | Route::Dev)
            || matches!(route(new), Route::Proc | Route::Dev)
        {
            return false;
        }
        let old = self.root.resolve_parent_path(old);
        let new = self.root.resolve_parent_path(new);
        self.root.rename(&old, &new)
    }

    fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize> {
        match route(path) {
            Route::Proc => self.procfs.write_at(path, offset, data),
            Route::Dev => self.devfs.write_at(path, offset, data),
            Route::Shm => self.shm.write_at(&Self::shm_path(path), offset, data),
            Route::Root => self.root.write_at(&self.root_path(path), offset, data),
        }
    }

    fn truncate(&mut self, path: &str, len: usize) -> bool {
        match route(path) {
            Route::Proc => false,
            Route::Dev => self.devfs.truncate(path, len),
            Route::Shm => self.shm.truncate(&Self::shm_path(path), len),
            Route::Root => self.root.truncate(&self.root_path(path), len),
        }
    }
    fn set_times(&mut self, path: &str, atime: Option<TimeSpec>, mtime: Option<TimeSpec>) -> bool {
        match route(path) {
            Route::Shm => self.shm.set_times(&Self::shm_path(path), atime, mtime),
            Route::Root => self.root.set_times(&self.root_path(path), atime, mtime),
            Route::Proc | Route::Dev => false,
        }
    }
    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        match route(path) {
            Route::Proc => self.procfs.read_at(path, offset, out),
            Route::Dev => self.devfs.read_at(path, offset, out),
            Route::Shm => self.shm.read_at(&Self::shm_path(path), offset, out),
            Route::Root => self.root.read_at(&self.root_path(path), offset, out),
        }
    }

    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        if path == "/" {
            let mut entries = self.root.list_dir("/")?;
            if !entries.iter().any(|(name, _)| name == "proc") {
                entries.push((String::from("proc"), true));
            }
            if !entries.iter().any(|(name, _)| name == "dev") {
                entries.push((String::from("dev"), true));
            }
            return Some(entries);
        }
        match route(path) {
            Route::Proc => self.procfs.list_dir(path),
            Route::Dev => self.devfs.list_dir(path),
            Route::Shm => self.shm.list_dir(&Self::shm_path(path)),
            Route::Root => self.root.list_dir(&self.root_path(path)),
        }
    }

    fn create_pipe(&mut self) -> usize {
        self.root.create_pipe()
    }

    fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize> {
        self.root.pipe_write(id, data)
    }

    fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize> {
        self.root.pipe_read(id, out)
    }

    fn pipe_poll(&self, id: usize) -> Option<PipePoll> {
        self.root.pipe_poll(id)
    }
}

pub fn install_from_ext4(ext4: ext4_view::Ext4) {
    install(Box::new(RootFs::new(Ext4Overlay::new(ext4))));
}
