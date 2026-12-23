//! In-memory writable VFS imported from the read-only ext4 root image.
//!
//! The basic test suite needs create/write/unlink/directory operations while
//! the kernel block layer is still read-only. The filesystem is therefore
//! snapshotted into kernel memory at boot, and all subsequent mutation stays in
//! this in-memory tree.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use ext4_view::{Ext4, Ext4Error};
use ostd::sync::Mutex;

pub struct VNode {
    pub is_dir: bool,
    pub data: Vec<u8>,
    pub inode: u64,
    pub mode: u32,
    pub nlink: u32,
}

#[derive(Clone, Copy)]
pub struct FileMeta {
    pub inode: u64,
    pub size: u64,
    pub mode: u32,
    pub nlink: u32,
}

struct Pipe {
    data: Vec<u8>,
}

pub struct Vfs {
    nodes: BTreeMap<String, VNode>,
    pipes: BTreeMap<usize, Pipe>,
    next_pipe: usize,
    next_inode: u64,
}

static VFS: Mutex<Option<Vfs>> = Mutex::new(None);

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

pub fn normalize(cwd: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        for component in cwd.split('/').filter(|part| !part.is_empty()) {
            parts.push(component);
        }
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

impl Vfs {
    fn import_dir(
        ext4: &Ext4,
        path: &str,
        nodes: &mut BTreeMap<String, VNode>,
        next_inode: &mut u64,
    ) -> Result<(), Ext4Error> {
        let meta = ext4.metadata(path)?;
        let inode = *next_inode;
        *next_inode += 1;
        nodes.insert(
            path.to_string(),
            VNode {
                is_dir: true,
                data: Vec::new(),
                inode,
                mode: 0o040755 | (meta.mode() as u32 & 0o777),
                nlink: 1,
            },
        );
        for entry in ext4.read_dir(path)? {
            let entry = entry?;
            let name = match entry.file_name().as_str() {
                Ok(name) => name,
                Err(_) => continue,
            };
            if name == "." || name == ".." {
                continue;
            }
            let child = join_path(path, name);
            let child_meta = entry.metadata()?;
            if child_meta.is_dir() {
                Self::import_dir(ext4, &child, nodes, next_inode)?;
            } else if child_meta.is_symlink() {
                continue;
            } else {
                let data = ext4.read(&child)?;
                let inode = *next_inode;
                *next_inode += 1;
                nodes.insert(
                    child,
                    VNode {
                        is_dir: false,
                        data,
                        inode,
                        mode: 0o100644 | (child_meta.mode() as u32 & 0o777),
                        nlink: 1,
                    },
                );
            }
        }
        Ok(())
    }

    pub fn from_ext4(ext4: &Ext4) -> Result<Self, Ext4Error> {
        let mut nodes = BTreeMap::new();
        let mut next_inode = 1;
        Self::import_dir(ext4, "/", &mut nodes, &mut next_inode)?;
        Ok(Self {
            nodes,
            pipes: BTreeMap::new(),
            next_pipe: 1,
            next_inode,
        })
    }

    fn parent_is_dir(&self, path: &str) -> bool {
        if path == "/" {
            return true;
        }
        match self.nodes.get(parent_path(path)) {
            Some(node) => node.is_dir,
            None => false,
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        self.nodes.contains_key(path)
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.nodes.get(path).map_or(false, |node| node.is_dir)
    }

    pub fn metadata(&self, path: &str) -> Option<FileMeta> {
        let node = self.nodes.get(path)?;
        Some(FileMeta {
            inode: node.inode,
            size: node.data.len() as u64,
            mode: node.mode,
            nlink: node.nlink,
        })
    }

    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let node = self.nodes.get(path)?;
        if node.is_dir {
            return None;
        }
        Some(node.data.clone())
    }

    pub fn create_file(&mut self, path: &str) -> bool {
        if self.nodes.contains_key(path) {
            return self.nodes[path].is_dir == false;
        }
        if !self.parent_is_dir(path) {
            return false;
        }
        let inode = self.next_inode;
        self.next_inode += 1;
        self.nodes.insert(
            path.to_string(),
            VNode {
                is_dir: false,
                data: Vec::new(),
                inode,
                mode: 0o100644,
                nlink: 1,
            },
        );
        true
    }

    pub fn mkdir(&mut self, path: &str) -> bool {
        if self.nodes.contains_key(path) || !self.parent_is_dir(path) {
            return false;
        }
        let inode = self.next_inode;
        self.next_inode += 1;
        self.nodes.insert(
            path.to_string(),
            VNode {
                is_dir: true,
                data: Vec::new(),
                inode,
                mode: 0o040755,
                nlink: 1,
            },
        );
        true
    }

    pub fn unlink(&mut self, path: &str) -> bool {
        match self.nodes.get(path) {
            Some(node) if !node.is_dir => {
                self.nodes.remove(path);
                true
            }
            _ => false,
        }
    }

    pub fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize> {
        let node = self.nodes.get_mut(path)?;
        if node.is_dir {
            return None;
        }
        let end = offset.checked_add(data.len())?;
        if end > node.data.len() {
            node.data.resize(end, 0);
        }
        node.data[offset..end].copy_from_slice(data);
        Some(data.len())
    }

    pub fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        let node = self.nodes.get(path)?;
        if node.is_dir || offset >= node.data.len() {
            return Some(0);
        }
        let available = node.data.len() - offset;
        let count = core::cmp::min(available, out.len());
        out[..count].copy_from_slice(&node.data[offset..offset + count]);
        Some(count)
    }

    pub fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        if !self.is_dir(path) {
            return None;
        }
        let mut entries = Vec::new();
        let prefix = if path == "/" { "/" } else { path };
        for (key, node) in &self.nodes {
            if key == path || key == "/" {
                continue;
            }
            let rest = if path == "/" {
                match key.strip_prefix('/') {
                    Some(rest) => rest,
                    None => continue,
                }
            } else {
                let Some(rest) = key.strip_prefix(prefix) else {
                    continue;
                };
                let Some(rest) = rest.strip_prefix('/') else {
                    continue;
                };
                rest
            };
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            entries.push((rest.to_string(), node.is_dir));
        }
        Some(entries)
    }

    pub fn create_pipe(&mut self) -> usize {
        let id = self.next_pipe;
        self.next_pipe += 1;
        self.pipes.insert(id, Pipe { data: Vec::new() });
        id
    }

    pub fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize> {
        let pipe = self.pipes.get_mut(&id)?;
        pipe.data.extend_from_slice(data);
        Some(data.len())
    }

    pub fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize> {
        let pipe = self.pipes.get_mut(&id)?;
        let count = core::cmp::min(pipe.data.len(), out.len());
        out[..count].copy_from_slice(&pipe.data[..count]);
        pipe.data.drain(..count);
        Some(count)
    }
}

/// Snapshots the mounted ext4 root into the global in-memory VFS.
pub fn install_from_ext4(ext4: &Ext4) -> Result<(), Ext4Error> {
    let vfs = Vfs::from_ext4(ext4)?;
    *VFS.lock() = Some(vfs);
    Ok(())
}

/// Runs `f` for the global VFS.
pub fn with_vfs<R>(f: impl FnOnce(&mut Vfs) -> R) -> Option<R> {
    let mut guard = VFS.lock();
    let vfs = guard.as_mut()?;
    Some(f(vfs))
}
