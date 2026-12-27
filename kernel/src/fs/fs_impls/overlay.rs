//! Read-through EXT4 filesystem with a writable in-memory overlay.

use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use ext4_view::Ext4;
use ostd::sync::{Mutex, SingleHart};

use crate::fs::fs_impls::mem::MemVfs;
use crate::fs::vfs::{FileMeta, PipePoll, TimeSpec};

const BASE_CACHE_LIMIT: usize = 4096;

pub struct Ext4Overlay {
    ext4: SingleHart<Ext4>,
    mem: MemVfs,
    whiteouts: BTreeSet<String>,
    map_cache: Mutex<BTreeMap<String, String>>,
    meta_cache: Mutex<BTreeMap<String, Option<FileMeta>>>,
}

fn join_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn parent_path(path: &str) -> &str {
    if path == "/" {
        return "/";
    }
    match path.rfind('/') {
        Some(0) => "/",
        Some(index) => &path[..index],
        None => "/",
    }
}

fn path_inode(path: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in path.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    (hash & 0x7fff_ffff) | 1
}

fn base_meta(path: &str, meta: &ext4_view::Metadata) -> FileMeta {
    let kind = if meta.is_dir() {
        0o040000
    } else if meta.is_symlink() {
        0o120000
    } else {
        0o100000
    };
    let atime = TimeSpec::default();
    let mtime = TimeSpec::default();
    FileMeta {
        inode: path_inode(path),
        size: meta.len(),
        mode: kind | u32::from(meta.mode()),
        nlink: 1,
        atime,
        mtime,
        ctime: mtime,
    }
}

impl Ext4Overlay {
    pub fn new(ext4: Ext4) -> Self {
        Self {
            ext4: SingleHart::new(ext4),
            mem: MemVfs::new(),
            whiteouts: BTreeSet::new(),
            map_cache: Mutex::new(BTreeMap::new()),
            meta_cache: Mutex::new(BTreeMap::new()),
        }
    }

    pub(crate) fn resolve_path<'a>(&self, path: &'a str) -> Cow<'a, str> {
        self.mem.resolve_path(path)
    }

    pub(crate) fn resolve_parent_path(&self, path: &str) -> String {
        self.mem.resolve_parent_path(path)
    }

    pub(crate) fn base_meta_direct(&self, path: &str) -> Option<FileMeta> {
        self.ext4
            .get()
            .metadata(path)
            .ok()
            .map(|meta| base_meta(path, &meta))
    }

    pub(crate) fn base_exists_direct(&self, path: &str) -> bool {
        self.base_meta_direct(path).is_some()
    }

    pub(crate) fn base_is_dir_direct(&self, path: &str) -> bool {
        self.base_meta_direct(path)
            .is_some_and(|meta| meta.mode & 0o170000 == 0o040000)
    }

    pub(crate) fn map_base_path(&self, path: &str) -> String {
        if let Some(cached) = self.map_cache.lock().get(path) {
            return cached.clone();
        }
        let mapped = self.map_base_path_uncached(path);
        if self.map_cache.lock().len() < BASE_CACHE_LIMIT {
            self.map_cache
                .lock()
                .insert(path.to_string(), mapped.clone());
        }
        mapped
    }

    pub(crate) fn base_meta_cached(&self, path: &str) -> Option<FileMeta> {
        if let Some(cached) = self.meta_cache.lock().get(path) {
            return *cached;
        }
        let mapped = self.map_base_path(path);
        let meta = self
            .ext4
            .get()
            .metadata(&mapped)
            .ok()
            .map(|meta| base_meta(path, &meta));
        if self.meta_cache.lock().len() < BASE_CACHE_LIMIT {
            self.meta_cache.lock().insert(path.to_string(), meta);
        }
        meta
    }

    pub(crate) fn map_base_path_uncached(&self, path: &str) -> String {
        if self.base_meta_direct(path).is_some() {
            return path.to_string();
        }
        match path {
            "/bin" => {
                if self.base_is_dir_direct("/glibc") {
                    return String::from("/glibc");
                }
                if self.base_is_dir_direct("/musl") {
                    return String::from("/musl");
                }
            }
            "/lib" | "/lib64" | "/usr/lib" | "/usr/lib64" => {
                if self.base_is_dir_direct("/glibc/lib") {
                    return String::from("/glibc/lib");
                }
                if self.base_is_dir_direct("/musl/lib") {
                    return String::from("/musl/lib");
                }
            }
            _ => {}
        }
        if let Some(rest) = path
            .strip_prefix("/lib/")
            .or_else(|| path.strip_prefix("/lib64/"))
            .or_else(|| path.strip_prefix("/usr/lib/"))
            .or_else(|| path.strip_prefix("/usr/lib64/"))
        {
            if rest.starts_with("ld-musl-") && self.base_exists_direct("/musl/lib/libc.so") {
                return String::from("/musl/lib/libc.so");
            }
            for suite in ["/glibc/lib/", "/musl/lib/"] {
                let candidate = format!("{suite}{rest}");
                if self.base_exists_direct(&candidate) {
                    return candidate;
                }
            }
        }
        if path.starts_with("/bin/") {
            if self.base_exists_direct("/glibc/busybox") {
                return String::from("/glibc/busybox");
            }
            if self.base_exists_direct("/musl/busybox") {
                return String::from("/musl/busybox");
            }
        }
        path.to_string()
    }

    pub(crate) fn base_exists(&self, path: &str) -> bool {
        self.base_meta_cached(path).is_some()
    }

    pub(crate) fn base_is_dir(&self, path: &str) -> bool {
        self.base_meta_cached(path)
            .is_some_and(|meta| meta.mode & 0o170000 == 0o040000)
    }

    pub(crate) fn combined_is_dir(&self, path: &str) -> bool {
        if self.whiteouts.contains(path) {
            return false;
        }
        if self.mem.exists(path) {
            return self.mem.is_dir(path);
        }
        self.base_is_dir(path)
    }

    pub(crate) fn ensure_parent_dirs(&mut self, path: &str) -> bool {
        let parent = parent_path(path);
        if parent == "/" {
            return true;
        }
        let mut current = String::new();
        for component in parent.split('/').filter(|part| !part.is_empty()) {
            current.push('/');
            current.push_str(component);
            if self.mem.exists(&current) {
                if !self.mem.is_dir(&current) {
                    return false;
                }
                continue;
            }
            if self.whiteouts.contains(&current) {
                return false;
            }
            if self.base_is_dir(&current) {
                if !self.mem.mkdir(&current) {
                    return false;
                }
            } else {
                return false;
            }
        }
        true
    }

    pub(crate) fn base_list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        let mapped = self.map_base_path(path);
        let ext4 = self.ext4.get();
        let entries = ext4.read_dir(&mapped).ok()?;
        let mut result = Vec::new();
        for entry in entries {
            let entry = entry.ok()?;
            let Ok(name) = entry.file_name().as_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            result.push((name.to_string(), is_dir));
        }
        Some(result)
    }

    pub(crate) fn materialize_base_file(&mut self, path: &str) -> bool {
        if self.mem.exists(path) {
            return !self.mem.is_dir(path);
        }
        let mapped = self.map_base_path(path);
        let Ok(data) = self.ext4.get().read(&mapped) else {
            return false;
        };
        if !self.ensure_parent_dirs(path) {
            return false;
        }
        if !self.mem.create_file(path) {
            return false;
        }
        self.mem
            .write_at(path, 0, &data)
            .is_some_and(|written| written == data.len())
    }
}

impl Ext4Overlay {
    pub(crate) fn exists(&self, path: &str) -> bool {
        if self.whiteouts.contains(path) {
            return false;
        }
        if self.mem.exists(path) {
            return true;
        }
        self.base_exists(path)
    }

    pub(crate) fn is_dir(&self, path: &str) -> bool {
        self.combined_is_dir(path)
    }

    pub(crate) fn metadata(&self, path: &str) -> Option<FileMeta> {
        if self.whiteouts.contains(path) {
            return None;
        }
        if self.mem.exists(path) {
            return self.mem.metadata(path);
        }
        self.base_meta_cached(path)
    }

    pub(crate) fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        if self.whiteouts.contains(path) {
            return None;
        }
        if self.mem.exists(path) {
            return self.mem.read_file(path);
        }
        let mapped = self.map_base_path(path);
        self.ext4.get().read(&mapped).ok()
    }

    pub(crate) fn create_file(&mut self, path: &str) -> bool {
        if self.exists(path) {
            return !self.is_dir(path);
        }
        if !self.ensure_parent_dirs(path) {
            return false;
        }
        self.mem.create_file(path)
    }

    pub(crate) fn mkdir(&mut self, path: &str) -> bool {
        if self.exists(path) {
            return false;
        }
        if !self.ensure_parent_dirs(path) {
            return false;
        }
        self.mem.mkdir(path)
    }

    pub(crate) fn unlink(&mut self, path: &str) -> Option<(Vec<u8>, FileMeta)> {
        let base = self.base_exists(path);
        let (data, meta) = if self.mem.exists(path) {
            if self.mem.is_dir(path) {
                return None;
            }
            self.mem.unlink(path)?
        } else if base {
            let mapped = self.map_base_path(path);
            let meta = self.metadata(path)?;
            let data = self.ext4.get().read(&mapped).ok()?;
            (data, meta)
        } else {
            return None;
        };
        if base {
            self.whiteouts.insert(path.to_string());
        }
        Some((data, meta))
    }

    pub(crate) fn remove_dir(&mut self, path: &str) -> bool {
        if path == "/" {
            return false;
        }
        let base = self.base_exists(path);
        if !self.mem.exists(path) && !base {
            return false;
        }
        if !self.combined_is_dir(path) {
            return false;
        }
        let entries = match self.list_dir(path) {
            Some(entries) if entries.is_empty() => entries,
            _ => return false,
        };
        let _ = entries;
        if self.mem.exists(path) && !self.mem.remove_dir(path) {
            return false;
        }
        if base {
            self.whiteouts.insert(path.to_string());
        }
        true
    }

    pub(crate) fn rename(&mut self, old: &str, new: &str) -> bool {
        if old == new {
            return self.exists(old);
        }
        if self.exists(new) || !self.exists(old) {
            return false;
        }
        if !self.ensure_parent_dirs(new) {
            return false;
        }
        let old_base = self.base_exists(old);
        if self.mem.exists(old) {
            if !self.mem.rename(old, new) {
                return false;
            }
        } else {
            if old_base && !self.materialize_base_file(old) {
                return false;
            }
            if !self.mem.rename(old, new) {
                return false;
            }
        }
        if old_base {
            self.whiteouts.insert(old.to_string());
        }
        true
    }

    pub(crate) fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize> {
        if self.whiteouts.contains(path) {
            return None;
        }
        if !self.mem.exists(path) {
            if !self.base_exists(path) || self.base_is_dir(path) {
                return None;
            }
            if !self.materialize_base_file(path) {
                return None;
            }
        }
        self.mem.write_at(path, offset, data)
    }

    pub(crate) fn truncate(&mut self, path: &str, len: usize) -> bool {
        if !self.exists(path) || self.is_dir(path) {
            return false;
        }
        if !self.mem.exists(path) && !self.materialize_base_file(path) {
            return false;
        }
        self.mem.truncate(path, len)
    }

    pub(crate) fn set_times(
        &mut self,
        path: &str,
        atime: Option<TimeSpec>,
        mtime: Option<TimeSpec>,
    ) -> bool {
        if self.whiteouts.contains(path) || !self.exists(path) {
            return false;
        }
        if !self.mem.exists(path) {
            if self.base_is_dir(path) {
                if !self.ensure_parent_dirs(path) {
                    return false;
                }
                if !self.mem.exists(path) && !self.mem.mkdir(path) {
                    return false;
                }
            } else if !self.materialize_base_file(path) {
                return false;
            }
        }
        self.mem.set_times(path, atime, mtime)
    }

    pub(crate) fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        if self.whiteouts.contains(path) {
            return Some(0);
        }
        if self.mem.exists(path) {
            return self.mem.read_at(path, offset, out);
        }
        let mapped = self.map_base_path(path);
        let ext4 = self.ext4.get();
        let mut file = ext4.open(&mapped).ok()?;
        file.seek_to(offset as u64).ok()?;
        file.read_bytes(out).ok()
    }

    pub(crate) fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        let base_entries = self.base_list_dir(path);
        let overlay_entries = self.mem.list_dir(path);
        if base_entries.is_none() && overlay_entries.is_none() {
            return None;
        }
        let mut merged: BTreeMap<String, bool> = BTreeMap::new();
        if let Some(entries) = base_entries {
            for (name, is_dir) in entries {
                let child = join_path(path, &name);
                if !self.whiteouts.contains(&child) {
                    merged.insert(name, is_dir);
                }
            }
        }
        if let Some(entries) = overlay_entries {
            for (name, is_dir) in entries {
                let child = join_path(path, &name);
                if !self.whiteouts.contains(&child) {
                    merged.insert(name, is_dir);
                }
            }
        }
        Some(merged.into_iter().collect())
    }

    pub(crate) fn create_pipe(&mut self) -> usize {
        self.mem.create_pipe()
    }

    pub(crate) fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize> {
        self.mem.pipe_write(id, data)
    }

    pub(crate) fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize> {
        self.mem.pipe_read(id, out)
    }

    pub(crate) fn pipe_poll(&self, id: usize) -> Option<PipePoll> {
        self.mem.pipe_poll(id)
    }
}
