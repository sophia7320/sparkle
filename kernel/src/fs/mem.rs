//! In-memory writable filesystem imported from the read-only ext4 root image.
//!
//! User processes need create/write/unlink/directory operations while the
//! kernel block layer is still read-only. The root is snapshotted into kernel
//! memory at boot, and all subsequent mutation stays in this tree.

use super::vfs::{install, FileMeta, Vfs};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use ext4_view::{Ext4, Ext4Error};

struct VNode {
    is_dir: bool,
    data: Vec<u8>,
    inode: u64,
    mode: u32,
    nlink: u32,
}

struct Pipe {
    data: Vec<u8>,
}

pub struct MemVfs {
    nodes: BTreeMap<String, VNode>,
    pipes: BTreeMap<usize, Pipe>,
    next_pipe: usize,
    next_inode: u64,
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

impl MemVfs {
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
            let Ok(name) = entry.file_name().as_str() else {
                continue;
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
        self.nodes
            .get(parent_path(path))
            .is_some_and(|node| node.is_dir)
    }
}

impl Vfs for MemVfs {
    fn exists(&self, path: &str) -> bool {
        self.nodes.contains_key(path)
    }

    fn is_dir(&self, path: &str) -> bool {
        self.nodes.get(path).is_some_and(|node| node.is_dir)
    }

    fn metadata(&self, path: &str) -> Option<FileMeta> {
        let node = self.nodes.get(path)?;
        Some(FileMeta {
            inode: node.inode,
            size: node.data.len() as u64,
            mode: node.mode,
            nlink: node.nlink,
        })
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let node = self.nodes.get(path)?;
        if node.is_dir {
            return None;
        }
        Some(node.data.clone())
    }

    fn create_file(&mut self, path: &str) -> bool {
        if let Some(node) = self.nodes.get(path) {
            return !node.is_dir;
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

    fn mkdir(&mut self, path: &str) -> bool {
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

    fn unlink(&mut self, path: &str) -> bool {
        match self.nodes.get(path) {
            Some(node) if !node.is_dir => {
                self.nodes.remove(path);
                true
            }
            _ => false,
        }
    }

    fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize> {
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

    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        let node = self.nodes.get(path)?;
        if node.is_dir || offset >= node.data.len() {
            return Some(0);
        }
        let available = node.data.len() - offset;
        let count = core::cmp::min(available, out.len());
        out[..count].copy_from_slice(&node.data[offset..offset + count]);
        Some(count)
    }

    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        if !self.is_dir(path) {
            return None;
        }
        let mut entries = Vec::new();
        for (key, node) in &self.nodes {
            let rest = if path == "/" {
                key.strip_prefix('/')
            } else {
                key.strip_prefix(path)
                    .and_then(|rest| rest.strip_prefix('/'))
            };
            let Some(rest) = rest else {
                continue;
            };
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            entries.push((rest.to_string(), node.is_dir));
        }
        Some(entries)
    }

    fn create_pipe(&mut self) -> usize {
        let id = self.next_pipe;
        self.next_pipe += 1;
        self.pipes.insert(id, Pipe { data: Vec::new() });
        id
    }

    fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize> {
        let pipe = self.pipes.get_mut(&id)?;
        pipe.data.extend_from_slice(data);
        Some(data.len())
    }

    fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize> {
        let pipe = self.pipes.get_mut(&id)?;
        let count = core::cmp::min(pipe.data.len(), out.len());
        out[..count].copy_from_slice(&pipe.data[..count]);
        pipe.data.drain(..count);
        Some(count)
    }
}

/// Snapshots the mounted ext4 root into the global in-memory VFS.
pub fn install_from_ext4(ext4: &Ext4) -> Result<(), Ext4Error> {
    let vfs = MemVfs::from_ext4(ext4)?;
    install(Box::new(vfs));
    Ok(())
}
