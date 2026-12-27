use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use ostd::mm::{MemoryAddr, UserAddr};
use ostd::sync::Mutex;

use crate::fs::vfs::{FileMeta, TimeSpec, with_vfs};
use crate::syscall::Errno;

use super::{copy_from_user, copy_to_user};

struct DetachedFile {
    data: Vec<u8>,
    meta: FileMeta,
    source_path: String,
}

enum FileTarget {
    Path(String),
    Detached(Arc<Mutex<DetachedFile>>),
}

struct FileDescInner {
    dir: bool,
    target: FileTarget,
    offset: usize,
    readable: bool,
    writable: bool,
    flags: usize,
}

/// Shared open file description: `Arc<FileDescription>` clones share offset,
/// access mode, status flags, and the path or detached backing store.
pub struct FileDescription {
    inner: Mutex<FileDescInner>,
}

/// Open descriptors are registered by path so `unlink`/`rename` can update
/// live open file descriptions, including children of renamed directories.
static OPEN_DESCRIPTIONS: Mutex<BTreeMap<String, Vec<Weak<FileDescription>>>> =
    Mutex::new(BTreeMap::new());

impl FileDescription {
    fn register(desc: Arc<Self>, path: &str) {
        let mut registry = OPEN_DESCRIPTIONS.lock();
        let entry = registry.entry(path.to_string()).or_default();
        entry.retain(|weak| weak.strong_count() > 0);
        entry.push(Arc::downgrade(&desc));
    }

    /// Creates a shared open description for a regular file path.
    pub fn new_file(path: String, readable: bool, writable: bool) -> Arc<Self> {
        let flags = match (readable, writable) {
            (true, true) => 2,
            (false, true) => 1,
            _ => 0,
        };
        let desc = Arc::new(Self {
            inner: Mutex::new(FileDescInner {
                dir: false,
                target: FileTarget::Path(path.clone()),
                offset: 0,
                readable,
                writable,
                flags,
            }),
        });
        Self::register(desc.clone(), &path);
        desc
    }

    /// Creates a shared open description for a directory path.
    pub fn new_dir(path: String) -> Arc<Self> {
        let desc = Arc::new(Self {
            inner: Mutex::new(FileDescInner {
                dir: true,
                target: FileTarget::Path(path.clone()),
                offset: 0,
                readable: false,
                writable: false,
                flags: 0,
            }),
        });
        Self::register(desc.clone(), &path);
        desc
    }

    pub fn writable(&self) -> bool {
        self.inner.lock().writable
    }

    pub fn flags(&self) -> usize {
        self.inner.lock().flags
    }

    pub fn set_flags(&self, arg: usize) {
        let mut inner = self.inner.lock();
        let access = inner.flags & 0x3;
        inner.flags = access | (arg & !0x3);
    }

    pub fn offset(&self) -> usize {
        self.inner.lock().offset
    }

    pub fn advance(&self, count: usize) {
        let mut inner = self.inner.lock();
        inner.offset = inner.offset.saturating_add(count);
    }

    /// Returns the current path for path-backed descriptions, `None` when detached.
    pub fn path(&self) -> Option<String> {
        match &self.inner.lock().target {
            FileTarget::Path(path) => Some(path.clone()),
            FileTarget::Detached(_) => None,
        }
    }

    /// Returns the path used for device-number lookup, even after detach.
    pub fn source_path(&self) -> String {
        match &self.inner.lock().target {
            FileTarget::Path(path) => path.clone(),
            FileTarget::Detached(detached) => detached.lock().source_path.clone(),
        }
    }

    pub fn metadata(&self) -> Result<FileMeta, Errno> {
        match &self.inner.lock().target {
            FileTarget::Path(path) => with_vfs(|vfs| vfs.metadata(path))
                .flatten()
                .ok_or(Errno::ENOENT),
            FileTarget::Detached(detached) => Ok(detached.lock().meta),
        }
    }

    pub fn lseek(&self, offset: isize, whence: usize) -> Result<isize, Errno> {
        let mut inner = self.inner.lock();
        if inner.dir {
            return Ok(inner.offset as isize);
        }
        let current = inner.offset as isize;
        let size = match &inner.target {
            FileTarget::Path(path) => with_vfs(|vfs| vfs.metadata(path))
                .flatten()
                .map(|meta| meta.size as isize)
                .unwrap_or(0),
            FileTarget::Detached(detached) => detached.lock().data.len() as isize,
        };
        let next = match whence {
            0 => offset,
            1 => current.checked_add(offset).ok_or(Errno::EINVAL)?,
            2 => size.checked_add(offset).ok_or(Errno::EINVAL)?,
            _ => return Err(Errno::EINVAL),
        };
        if next < 0 {
            return Err(Errno::EINVAL);
        }
        inner.offset = next as usize;
        Ok(next)
    }

    pub fn read_at(&self, addr: UserAddr, len: usize) -> Result<usize, Errno> {
        let mut inner = self.inner.lock();
        if !inner.readable {
            return Err(Errno::EBADF);
        }
        let offset = inner.offset;
        let total = match &inner.target {
            FileTarget::Path(path) => read_path_at(path, offset, addr, len)?,
            FileTarget::Detached(detached) => {
                read_slice_at(&detached.lock().data, offset, addr, len)?
            }
        };
        inner.offset = offset.checked_add(total).ok_or(Errno::ERANGE)?;
        Ok(total)
    }

    pub fn write_at(&self, addr: UserAddr, len: usize) -> Result<usize, Errno> {
        let mut inner = self.inner.lock();
        if !inner.writable {
            return Err(Errno::EBADF);
        }
        let offset = inner.offset;
        let total = match &inner.target {
            FileTarget::Path(path) => write_path_at(path, offset, addr, len)?,
            FileTarget::Detached(detached) => {
                let mut detached = detached.lock();
                let result = write_slice_at(&mut detached.data, offset, addr, len);
                detached.meta.size = detached.data.len() as u64;
                result?
            }
        };
        inner.offset = offset.checked_add(total).ok_or(Errno::ERANGE)?;
        Ok(total)
    }

    pub fn pread(&self, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno> {
        let inner = self.inner.lock();
        if !inner.readable {
            return Err(Errno::EBADF);
        }
        match &inner.target {
            FileTarget::Path(path) => read_path_at(path, offset, addr, len),
            FileTarget::Detached(detached) => {
                read_slice_at(&detached.lock().data, offset, addr, len)
            }
        }
    }

    pub fn pwrite(&self, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno> {
        let inner = self.inner.lock();
        if !inner.writable {
            return Err(Errno::EBADF);
        }
        match &inner.target {
            FileTarget::Path(path) => write_path_at(path, offset, addr, len),
            FileTarget::Detached(detached) => {
                let mut detached = detached.lock();
                let result = write_slice_at(&mut detached.data, offset, addr, len);
                detached.meta.size = detached.data.len() as u64;
                result
            }
        }
    }

    /// Truncates the backing file; detached files resize their retained data.
    pub fn truncate(&self, len: usize) -> Result<(), Errno> {
        let inner = self.inner.lock();
        match &inner.target {
            FileTarget::Path(path) => {
                let truncated = with_vfs(|vfs| vfs.truncate(path, len)).ok_or(Errno::ENOENT)?;
                if truncated {
                    Ok(())
                } else {
                    Err(Errno::EINVAL)
                }
            }
            FileTarget::Detached(detached) => {
                let mut detached = detached.lock();
                detached.data.resize(len, 0);
                detached.meta.size = len as u64;
                Ok(())
            }
        }
    }

    /// Reads the full content for file-backed `mmap`; unlinked files use retained data.
    pub fn mmap_data(&self) -> Result<Vec<u8>, Errno> {
        match &self.inner.lock().target {
            FileTarget::Path(path) => with_vfs(|vfs| vfs.read_file(path))
                .flatten()
                .ok_or(Errno::ENOENT),
            FileTarget::Detached(detached) => Ok(detached.lock().data.clone()),
        }
    }

    /// Updates atime/mtime; `None` leaves the timestamp unchanged.
    pub fn set_times(&self, atime: Option<TimeSpec>, mtime: Option<TimeSpec>) -> Result<(), Errno> {
        let inner = self.inner.lock();
        match &inner.target {
            FileTarget::Path(path) => {
                let found = with_vfs(|vfs| vfs.set_times(path, atime, mtime) || vfs.exists(path))
                    .ok_or(Errno::ENOENT)?;
                if found { Ok(()) } else { Err(Errno::ENOENT) }
            }
            FileTarget::Detached(detached) => {
                let mut detached = detached.lock();
                if let Some(time) = atime {
                    detached.meta.atime = time;
                }
                if let Some(time) = mtime {
                    detached.meta.mtime = time;
                }
                if atime.is_some() || mtime.is_some() {
                    detached.meta.ctime = TimeSpec::now();
                }
                Ok(())
            }
        }
    }
}

pub fn has_open_path(path: &str) -> bool {
    let mut registry = OPEN_DESCRIPTIONS.lock();
    let Some(list) = registry.get_mut(path) else {
        return false;
    };
    list.retain(|weak| weak.strong_count() > 0);
    if list.is_empty() {
        registry.remove(path);
        false
    } else {
        true
    }
}

fn take_live(path: &str) -> Vec<Arc<FileDescription>> {
    OPEN_DESCRIPTIONS
        .lock()
        .remove(path)
        .map(|weaks| {
            weaks
                .into_iter()
                .filter_map(|weak| weak.upgrade())
                .collect()
        })
        .unwrap_or_default()
}

/// Switches every live open description of `path` to a shared detached snapshot.
pub fn detach_path(path: &str, data: Vec<u8>, meta: FileMeta) {
    let descriptions = take_live(path);
    if descriptions.is_empty() {
        return;
    }
    let detached = Arc::new(Mutex::new(DetachedFile {
        data,
        meta: FileMeta {
            nlink: meta.nlink.saturating_sub(1),
            ..meta
        },
        source_path: path.to_string(),
    }));
    for desc in descriptions {
        let mut inner = desc.inner.lock();
        if let FileTarget::Path(current) = &inner.target {
            if current == path {
                inner.target = FileTarget::Detached(detached.clone());
            }
        }
    }
}

/// Updates stored paths for live descriptions of `old` and its children to `new`.
pub fn rename_path(old: &str, new: &str) {
    let prefix = format!("{old}/");
    let mut moved: Vec<(String, Arc<FileDescription>)> = Vec::new();
    {
        let mut registry = OPEN_DESCRIPTIONS.lock();
        let keys: Vec<String> = registry
            .keys()
            .filter(|key| key.as_str() == old || key.starts_with(&prefix))
            .cloned()
            .collect();
        for key in keys {
            let Some(weaks) = registry.remove(&key) else {
                continue;
            };
            let suffix = key.strip_prefix(old).unwrap_or("");
            let new_key = format!("{new}{suffix}");
            for weak in weaks {
                if let Some(desc) = weak.upgrade() {
                    moved.push((new_key.clone(), desc));
                }
            }
        }
    }
    if moved.is_empty() {
        return;
    }
    for (_, desc) in &moved {
        let mut inner = desc.inner.lock();
        if let FileTarget::Path(current) = &mut inner.target {
            if current == old {
                *current = new.to_string();
            } else if let Some(rest) = current.strip_prefix(&prefix) {
                *current = format!("{new}/{rest}");
            }
        }
    }
    let mut registry = OPEN_DESCRIPTIONS.lock();
    for (new_key, desc) in moved {
        registry
            .entry(new_key)
            .or_default()
            .push(Arc::downgrade(&desc));
    }
}

fn read_path_at(path: &str, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno> {
    let mut total = 0usize;
    let mut chunk = [0u8; 1024];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let file_offset = offset.checked_add(total).ok_or(Errno::ERANGE)?;
        let count = with_vfs(|vfs| vfs.read_at(path, file_offset, &mut chunk[..want]))
            .flatten()
            .ok_or(Errno::ENOENT)?;
        if count == 0 {
            break;
        }
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_to_user(va, &chunk[..count])?;
        total += count;
        if count < want {
            break;
        }
    }
    Ok(total)
}

fn write_path_at(path: &str, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno> {
    let mut total = 0usize;
    let mut chunk = [0u8; 512];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_from_user(va, &mut chunk[..want])?;
        let file_offset = offset.checked_add(total).ok_or(Errno::ERANGE)?;
        let count = with_vfs(|vfs| vfs.write_at(path, file_offset, &chunk[..want]))
            .flatten()
            .ok_or(Errno::ENOENT)?;
        total += count;
        if count == 0 || count < want {
            break;
        }
    }
    Ok(total)
}

fn read_slice_at(data: &[u8], offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno> {
    if offset >= data.len() {
        return Ok(0);
    }
    let total = core::cmp::min(len, data.len() - offset);
    let mut done = 0usize;
    while done < total {
        let want = core::cmp::min(total - done, 1024);
        let va = addr.checked_add(done).ok_or(Errno::EFAULT)?;
        copy_to_user(va, &data[offset + done..offset + done + want])?;
        done += want;
    }
    Ok(done)
}

fn write_slice_at(
    data: &mut Vec<u8>,
    offset: usize,
    addr: UserAddr,
    len: usize,
) -> Result<usize, Errno> {
    let mut total = 0usize;
    let mut chunk = [0u8; 512];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_from_user(va, &mut chunk[..want])?;
        let start = offset.checked_add(total).ok_or(Errno::ERANGE)?;
        let end = start.checked_add(want).ok_or(Errno::ERANGE)?;
        if end > data.len() {
            data.resize(end, 0);
        }
        data[start..end].copy_from_slice(&chunk[..want]);
        total += want;
    }
    Ok(total)
}
