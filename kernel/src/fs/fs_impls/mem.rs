//! In-memory writable filesystem imported from the read-only ext4 root image.
//!
//! User processes need create/write/unlink/directory operations while the
//! kernel block layer is still read-only. The root is snapshotted into kernel
//! memory at boot, and all subsequent mutation stays in this tree.

use crate::fs::vfs::{FileMeta, PipePoll, TimeSpec};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone)]
struct VNode {
    is_dir: bool,
    data: Vec<u8>,
    inode: u64,
    mode: u32,
    nlink: u32,
    target: Option<String>,
    atime: TimeSpec,
    mtime: TimeSpec,
    ctime: TimeSpec,
}

pub(crate) const PIPE_CAPACITY: usize = 16 * 1024;

struct Pipe {
    data: VecDeque<u8>,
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
    pub(crate) fn new() -> Self {
        let now = TimeSpec::now();
        let mut nodes = BTreeMap::new();
        nodes.insert("/".to_string(), VNode {
            is_dir: true,
            data: Vec::new(),
            inode: 1,
            mode: 0o040755,
            nlink: 2,
            target: None,
            atime: now,
            mtime: now,
            ctime: now,
        });
        Self {
            nodes,
            pipes: BTreeMap::new(),
            next_pipe: 1,
            next_inode: 2,
        }
    }

    pub(crate) fn resolve_parent_path(&self, path: &str) -> String {
        if path == "/" {
            return "/".to_string();
        }
        let parent = parent_path(path);
        let name = path.rsplit('/').next().unwrap_or("");
        let resolved_parent = self.resolve_path(parent);
        join_path(&resolved_parent, name)
    }

    pub(crate) fn resolve_path(&self, path: &str) -> String {
        let mut work = crate::fs::vfs::normalize("/", path);
        for _ in 0..8 {
            let parts: Vec<&str> = work.split('/').filter(|part| !part.is_empty()).collect();
            let mut resolved: Vec<&str> = Vec::new();
            let mut restarted = None;
            for (index, part) in parts.iter().copied().enumerate() {
                if part == "." {
                    continue;
                }
                if part == ".." {
                    resolved.pop();
                    continue;
                }
                resolved.push(part);
                let candidate = if resolved.len() == 1 {
                    format!("/{}", resolved[0])
                } else {
                    format!("/{}", resolved.join("/"))
                };
                if let Some(target) = self
                    .nodes
                    .get(&candidate)
                    .and_then(|node| node.target.as_ref())
                {
                    let parent = if resolved.len() <= 1 {
                        String::from("/")
                    } else {
                        format!("/{}", resolved[..resolved.len() - 1].join("/"))
                    };
                    let base = if target.starts_with('/') {
                        target.clone()
                    } else if parent == "/" {
                        format!("/{target}")
                    } else {
                        format!("{parent}/{target}")
                    };
                    let remainder = parts[index + 1..].join("/");
                    let full = if remainder.is_empty() {
                        base
                    } else {
                        format!("{base}/{remainder}")
                    };
                    restarted = Some(crate::fs::vfs::normalize("/", &full));
                    break;
                }
            }
            match restarted {
                Some(next) => work = next,
                None => return work,
            }
        }
        work
    }

    pub(crate) fn parent_is_dir(&self, path: &str) -> bool {
        if path == "/" {
            return true;
        }
        self.nodes
            .get(parent_path(path))
            .is_some_and(|node| node.is_dir)
    }
}

impl MemVfs {
    pub(crate) fn exists(&self, path: &str) -> bool {
        self.nodes.contains_key(path)
    }

    pub(crate) fn is_dir(&self, path: &str) -> bool {
        self.nodes.get(path).is_some_and(|node| node.is_dir)
    }

    pub(crate) fn metadata(&self, path: &str) -> Option<FileMeta> {
        let node = self.nodes.get(path)?;
        Some(FileMeta {
            inode: node.inode,
            size: node.data.len() as u64,
            mode: node.mode,
            nlink: node.nlink,
            atime: node.atime,
            mtime: node.mtime,
            ctime: node.ctime,
        })
    }

    pub(crate) fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let node = self.nodes.get(path)?;
        if node.is_dir {
            return None;
        }
        Some(node.data.clone())
    }

    pub(crate) fn create_file(&mut self, path: &str) -> bool {
        if let Some(node) = self.nodes.get(path) {
            return !node.is_dir;
        }
        if !self.parent_is_dir(path) {
            return false;
        }
        let inode = self.next_inode;
        self.next_inode += 1;
        let now = TimeSpec::now();
        self.nodes.insert(path.to_string(), VNode {
            is_dir: false,
            data: Vec::new(),
            inode,
            mode: 0o100644,
            nlink: 1,
            target: None,
            atime: now,
            mtime: now,
            ctime: now,
        });
        true
    }

    pub(crate) fn mkdir(&mut self, path: &str) -> bool {
        if self.nodes.contains_key(path) || !self.parent_is_dir(path) {
            return false;
        }
        let inode = self.next_inode;
        self.next_inode += 1;
        let now = TimeSpec::now();
        self.nodes.insert(path.to_string(), VNode {
            is_dir: true,
            data: Vec::new(),
            inode,
            mode: 0o040755,
            nlink: 1,
            target: None,
            atime: now,
            mtime: now,
            ctime: now,
        });
        true
    }

    pub(crate) fn unlink(&mut self, path: &str) -> Option<(Vec<u8>, FileMeta)> {
        let node = self.nodes.get(path)?;
        if node.is_dir {
            return None;
        }
        let node = self.nodes.remove(path)?;
        let size = node.data.len() as u64;
        Some((node.data, FileMeta {
            inode: node.inode,
            size,
            mode: node.mode,
            nlink: node.nlink,
            atime: node.atime,
            mtime: node.mtime,
            ctime: node.ctime,
        }))
    }

    pub(crate) fn remove_dir(&mut self, path: &str) -> bool {
        if !self.is_dir(path) || path == "/" {
            return false;
        }
        let prefix = format!("{path}/");
        if self.nodes.keys().any(|key| key.starts_with(&prefix)) {
            return false;
        }
        self.nodes.remove(path);
        true
    }

    pub(crate) fn rename(&mut self, old: &str, new: &str) -> bool {
        if old == new {
            return self.nodes.contains_key(old);
        }
        if !self.parent_is_dir(new) || self.nodes.contains_key(new) {
            return false;
        }
        let Some(node) = self.nodes.remove(old) else {
            return false;
        };
        let prefix = format!("{old}/");
        let children: Vec<(String, VNode)> = self
            .nodes
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(key, node)| (key.clone(), node.clone()))
            .collect();
        for (key, child) in children {
            self.nodes.remove(&key);
            let suffix = &key[old.len()..];
            self.nodes.insert(format!("{new}{suffix}"), child);
        }
        self.nodes.insert(new.to_string(), node);
        true
    }

    pub(crate) fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize> {
        let node = self.nodes.get_mut(path)?;
        if node.is_dir {
            return None;
        }
        let end = offset.checked_add(data.len())?;
        if end > node.data.len() {
            node.data.resize(end, 0);
        }
        node.data[offset..end].copy_from_slice(data);
        let now = TimeSpec::now();
        node.mtime = now;
        node.ctime = now;
        Some(data.len())
    }

    pub(crate) fn truncate(&mut self, path: &str, len: usize) -> bool {
        let Some(node) = self.nodes.get_mut(path) else {
            return false;
        };
        if node.is_dir {
            return false;
        }
        node.data.resize(len, 0);
        let now = TimeSpec::now();
        node.mtime = now;
        node.ctime = now;
        true
    }

    pub(crate) fn set_times(
        &mut self,
        path: &str,
        atime: Option<TimeSpec>,
        mtime: Option<TimeSpec>,
    ) -> bool {
        let Some(node) = self.nodes.get_mut(path) else {
            return false;
        };
        if let Some(time) = atime {
            node.atime = time;
        }
        if let Some(time) = mtime {
            node.mtime = time;
        }
        if atime.is_some() || mtime.is_some() {
            node.ctime = TimeSpec::now();
        }
        true
    }

    pub(crate) fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        let node = self.nodes.get(path)?;
        if node.is_dir || offset >= node.data.len() {
            return Some(0);
        }
        let available = node.data.len() - offset;
        let count = core::cmp::min(available, out.len());
        out[..count].copy_from_slice(&node.data[offset..offset + count]);
        Some(count)
    }

    pub(crate) fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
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

    pub(crate) fn create_pipe(&mut self) -> usize {
        let id = self.next_pipe;
        self.next_pipe += 1;
        self.pipes.insert(id, Pipe {
            data: VecDeque::new(),
        });
        id
    }

    pub(crate) fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize> {
        let pipe = self.pipes.get_mut(&id)?;
        let free = PIPE_CAPACITY.saturating_sub(pipe.data.len());
        let count = core::cmp::min(free, data.len());
        pipe.data.extend(data[..count].iter().copied());
        Some(count)
    }

    pub(crate) fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize> {
        let pipe = self.pipes.get_mut(&id)?;
        let count = core::cmp::min(pipe.data.len(), out.len());
        out[..count]
            .iter_mut()
            .zip(pipe.data.drain(..count))
            .for_each(|(slot, byte)| *slot = byte);
        Some(count)
    }

    pub(crate) fn pipe_poll(&self, id: usize) -> Option<PipePoll> {
        let pipe = self.pipes.get(&id)?;
        Some(PipePoll {
            readable: !pipe.data.is_empty(),
            writable: pipe.data.len() < PIPE_CAPACITY,
        })
    }
}
