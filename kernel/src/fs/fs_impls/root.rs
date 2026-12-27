//! Composite root filesystem dispatching `/proc` and `/dev` subtrees.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use ostd::sync::Mutex;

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
    root: Mutex<Ext4Overlay>,
    procfs: Mutex<ProcFs>,
    devfs: Mutex<DevFs>,
    shm: Mutex<MemVfs>,
}

impl RootFs {
    pub fn new(root: Ext4Overlay) -> Self {
        let mut shm = MemVfs::new();
        shm.mkdir("/shm");
        Self {
            root: Mutex::new(root),
            procfs: Mutex::new(ProcFs),
            devfs: Mutex::new(DevFs),
            shm: Mutex::new(shm),
        }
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
            Route::Proc => self.procfs.lock().exists(path),
            Route::Dev => self.devfs.lock().exists(path),
            Route::Shm => self.shm.lock().exists(&Self::shm_path(path)),
            Route::Root => {
                let root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.exists(mapped.as_ref())
            }
        }
    }

    fn is_dir(&self, path: &str) -> bool {
        if path == "/" {
            return true;
        }
        match route(path) {
            Route::Proc => self.procfs.lock().is_dir(path),
            Route::Dev => self.devfs.lock().is_dir(path),
            Route::Shm => self.shm.lock().is_dir(&Self::shm_path(path)),
            Route::Root => {
                let root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.is_dir(mapped.as_ref())
            }
        }
    }

    fn metadata(&self, path: &str) -> Option<FileMeta> {
        match route(path) {
            Route::Proc => self.procfs.lock().metadata(path),
            Route::Dev => self.devfs.lock().metadata(path),
            Route::Shm => self.shm.lock().metadata(&Self::shm_path(path)),
            Route::Root => {
                let root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.metadata(mapped.as_ref())
            }
        }
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        match route(path) {
            Route::Proc => self.procfs.lock().read_file(path),
            Route::Dev => self.devfs.lock().read_file(path),
            Route::Shm => self.shm.lock().read_file(&Self::shm_path(path)),
            Route::Root => {
                let root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.read_file(mapped.as_ref())
            }
        }
    }

    fn create_file(&self, path: &str) -> bool {
        match route(path) {
            Route::Proc | Route::Dev => false,
            Route::Shm => self.shm.lock().create_file(&Self::shm_path(path)),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.create_file(mapped.as_ref())
            }
        }
    }

    fn mkdir(&self, path: &str) -> bool {
        match route(path) {
            Route::Proc | Route::Dev => false,
            Route::Shm => self.shm.lock().mkdir(&Self::shm_path(path)),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.mkdir(mapped.as_ref())
            }
        }
    }

    fn unlink(&self, path: &str) -> Option<(Vec<u8>, FileMeta)> {
        match route(path) {
            Route::Proc | Route::Dev => None,
            Route::Shm => self.shm.lock().unlink(&Self::shm_path(path)),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_parent_path(path);
                root.unlink(&mapped)
            }
        }
    }

    fn remove_dir(&self, path: &str) -> bool {
        match route(path) {
            Route::Proc | Route::Dev => false,
            Route::Shm => self.shm.lock().remove_dir(&Self::shm_path(path)),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_parent_path(path);
                root.remove_dir(&mapped)
            }
        }
    }

    fn rename(&self, old: &str, new: &str) -> bool {
        let old_is_shm = matches!(route(old), Route::Shm);
        let new_is_shm = matches!(route(new), Route::Shm);
        if old_is_shm || new_is_shm {
            return if old_is_shm && new_is_shm {
                let mut shm = self.shm.lock();
                let old_path = Self::shm_path(old);
                let new_path = Self::shm_path(new);
                shm.rename(&old_path, &new_path)
            } else {
                false
            };
        }
        if matches!(route(old), Route::Proc | Route::Dev)
            || matches!(route(new), Route::Proc | Route::Dev)
        {
            return false;
        }
        let mut root = self.root.lock();
        let old = root.resolve_parent_path(old);
        let new = root.resolve_parent_path(new);
        root.rename(&old, &new)
    }

    fn write_at(&self, path: &str, offset: usize, data: &[u8]) -> Option<usize> {
        match route(path) {
            Route::Proc => self.procfs.lock().write_at(path, offset, data),
            Route::Dev => self.devfs.lock().write_at(path, offset, data),
            Route::Shm => self
                .shm
                .lock()
                .write_at(&Self::shm_path(path), offset, data),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.write_at(mapped.as_ref(), offset, data)
            }
        }
    }

    fn truncate(&self, path: &str, len: usize) -> bool {
        match route(path) {
            Route::Proc => false,
            Route::Dev => self.devfs.lock().truncate(path, len),
            Route::Shm => self.shm.lock().truncate(&Self::shm_path(path), len),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.truncate(mapped.as_ref(), len)
            }
        }
    }

    fn set_times(&self, path: &str, atime: Option<TimeSpec>, mtime: Option<TimeSpec>) -> bool {
        match route(path) {
            Route::Shm => self
                .shm
                .lock()
                .set_times(&Self::shm_path(path), atime, mtime),
            Route::Root => {
                let mut root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.set_times(mapped.as_ref(), atime, mtime)
            }
            Route::Proc | Route::Dev => false,
        }
    }

    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        match route(path) {
            Route::Proc => self.procfs.lock().read_at(path, offset, out),
            Route::Dev => self.devfs.lock().read_at(path, offset, out),
            Route::Shm => self.shm.lock().read_at(&Self::shm_path(path), offset, out),
            Route::Root => {
                let root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.read_at(mapped.as_ref(), offset, out)
            }
        }
    }

    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        if path == "/" {
            let root = self.root.lock();
            let mut entries = root.list_dir("/")?;
            if !entries.iter().any(|(name, _)| name == "proc") {
                entries.push((String::from("proc"), true));
            }
            if !entries.iter().any(|(name, _)| name == "dev") {
                entries.push((String::from("dev"), true));
            }
            return Some(entries);
        }
        match route(path) {
            Route::Proc => self.procfs.lock().list_dir(path),
            Route::Dev => self.devfs.lock().list_dir(path),
            Route::Shm => self.shm.lock().list_dir(&Self::shm_path(path)),
            Route::Root => {
                let root = self.root.lock();
                let mapped = root.resolve_path(path);
                root.list_dir(mapped.as_ref())
            }
        }
    }

    fn create_pipe(&self) -> usize {
        self.root.lock().create_pipe()
    }

    fn pipe_write(&self, id: usize, data: &[u8]) -> Option<usize> {
        self.root.lock().pipe_write(id, data)
    }

    fn pipe_read(&self, id: usize, out: &mut [u8]) -> Option<usize> {
        self.root.lock().pipe_read(id, out)
    }

    fn pipe_poll(&self, id: usize) -> Option<PipePoll> {
        self.root.lock().pipe_poll(id)
    }
}

pub fn install_from_ext4(ext4: ext4_view::Ext4) {
    install(Box::new(RootFs::new(Ext4Overlay::new(ext4))));
}
