//! File descriptor tables, open file descriptions, and descriptor dispatch.
//!
//! A [`FileObject`] is what an fd slot refers to. Path-backed files and
//! directories hold an `Arc<FileDescription>` so `dup`, `dup3`, and `fork`
//! share one open file description (offset and status flags), while `close`
//! only removes the fd slot. When a path is unlinked, every live description
//! registered for that path is switched to a shared detached snapshot so
//! existing descriptors keep reading, writing, truncating, stat-ing, and
//! mapping the unlinked file. Renaming a path updates the stored path of open
//! descriptions.
//!
//! A [`FdTable`] wraps its slot vector in an `Arc<Mutex<...>>`; `fork` clones
//! the slots (sharing descriptions), and `CLONE_FILES` shares the table.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use ostd::mm::{MemoryAddr, UserAddr};
use ostd::sync::Mutex;

use crate::fs::vfs::{FileMeta, PipePoll, TimeSpec, with_vfs};
use crate::syscall::{Errno, SyscallResult};
use crate::task::process::{
    has_pipe_reader, has_pipe_writer, wait_pipe_read, wait_pipe_write, wake_pipe_readers,
    wake_pipe_writers, with_current_process,
};

pub const MAX_FDS: usize = 1024;

pub const POLLIN: u16 = 0x1;
pub const POLLOUT: u16 = 0x4;
pub const POLLERR: u16 = 0x8;
pub const POLLHUP: u16 = 0x10;
pub const POLLNVAL: u16 = 0x20;

pub const O_NONBLOCK: usize = 0x800;
pub const O_CLOEXEC: usize = 0x80000;
pub const FD_CLOEXEC: usize = 1;
pub const SOCK_NONBLOCK: usize = O_NONBLOCK;
pub const SOCK_CLOEXEC: usize = O_CLOEXEC;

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

fn copy_to_user(addr: UserAddr, data: &[u8]) -> Result<(), Errno> {
    crate::mm::copy_to_user(addr, data)
}

fn copy_from_user(addr: UserAddr, data: &mut [u8]) -> Result<(), Errno> {
    crate::mm::copy_from_user(addr, data)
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

/// A descriptor target stored in an fd slot.
#[derive(Clone)]
pub enum FileObject {
    Stdin,
    Stdout,
    Stderr,
    File(Arc<FileDescription>),
    Dir(Arc<FileDescription>),
    PipeRead(usize),
    PipeWrite(usize),
    SocketPair {
        read_id: usize,
        write_id: usize,
        flags: Arc<AtomicUsize>,
    },
    Socket(usize),
}

impl FileObject {
    fn matches_pipe_writer(&self, id: usize) -> bool {
        match self {
            FileObject::PipeWrite(writer) => *writer == id,
            FileObject::SocketPair { write_id, .. } => *write_id == id,
            FileObject::Socket(token) => *token == id,
            _ => false,
        }
    }

    fn matches_pipe_reader(&self, id: usize) -> bool {
        match self {
            FileObject::PipeRead(reader) => *reader == id,
            FileObject::SocketPair { read_id, .. } => *read_id == id,
            _ => false,
        }
    }

    fn record_close(&self, events: &mut CloseEvents) {
        match self {
            FileObject::PipeRead(id) => events.wake_writers.push(*id),
            FileObject::PipeWrite(id) => events.wake_readers.push(*id),
            FileObject::SocketPair {
                read_id, write_id, ..
            } => {
                events.wake_writers.push(*read_id);
                events.wake_readers.push(*write_id);
            }
            FileObject::Socket(token) => events.net_tokens.push(*token),
            _ => {}
        }
    }
}

/// Wakeups and socket cleanup produced by closing descriptors; apply after
/// dropping the task manager lock.
#[derive(Default)]
pub struct CloseEvents {
    pub wake_readers: Vec<usize>,
    pub wake_writers: Vec<usize>,
    pub net_tokens: Vec<usize>,
}

impl CloseEvents {
    pub fn record(&mut self, object: &FileObject) {
        object.record_close(self);
    }

    pub fn append(&mut self, mut other: Self) {
        self.wake_readers.append(&mut other.wake_readers);
        self.wake_writers.append(&mut other.wake_writers);
        self.net_tokens.append(&mut other.net_tokens);
    }

    pub fn wake(&mut self) {
        for id in self.wake_readers.drain(..) {
            wake_pipe_readers(id);
        }
        for id in self.wake_writers.drain(..) {
            wake_pipe_writers(id);
        }
        if !self.net_tokens.is_empty() {
            for token in self.net_tokens.drain(..) {
                if !has_pipe_writer(token) {
                    crate::net::with_net(|state| {
                        state.sockets.remove(&token);
                    });
                }
            }
            crate::net::wake_net();
        }
    }
}

#[derive(Clone)]
struct FdSlot {
    object: FileObject,
    cloexec: bool,
}

impl FdSlot {
    fn new(object: FileObject, cloexec: bool) -> Self {
        Self { object, cloexec }
    }
}

/// Per-process fd slot table; `CLONE_FILES` shares the same slots through `Arc`.
#[derive(Clone)]
pub struct FdTable {
    slots: Arc<Mutex<Vec<Option<FdSlot>>>>,
}

impl FdTable {
    pub fn new() -> Self {
        Self {
            slots: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn stdio() -> Self {
        Self {
            slots: Arc::new(Mutex::new(vec![
                Some(FdSlot::new(FileObject::Stdin, false)),
                Some(FdSlot::new(FileObject::Stdout, false)),
                Some(FdSlot::new(FileObject::Stderr, false)),
            ])),
        }
    }

    /// Creates an independent fd table (fork) whose slots share descriptions.
    pub fn fork_clone(&self) -> Self {
        let slots = self.slots.lock().clone();
        Self {
            slots: Arc::new(Mutex::new(slots)),
        }
    }

    /// Shares the same fd table (`CLONE_FILES`).
    pub fn share(&self) -> Self {
        Self {
            slots: Arc::clone(&self.slots),
        }
    }

    /// Reports whether two tables are the same shared `CLONE_FILES` table.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.slots, &other.slots)
    }

    fn alloc_slot(
        &self,
        min: usize,
        object: FileObject,
        cloexec: bool,
        limit: usize,
    ) -> Result<usize, Errno> {
        let limit = core::cmp::min(limit, MAX_FDS);
        if min >= limit {
            return Err(Errno::EMFILE);
        }
        let mut slots = self.slots.lock();
        let upper = core::cmp::min(slots.len(), limit);
        if let Some(index) = (min..upper).find(|&index| slots[index].is_none()) {
            slots[index] = Some(FdSlot::new(object, cloexec));
            return Ok(index);
        }
        let index = core::cmp::max(min, slots.len());
        if index >= limit {
            return Err(Errno::EMFILE);
        }
        let needed = index + 1 - slots.len();
        slots.try_reserve(needed).map_err(|_| Errno::ENOMEM)?;
        slots.resize(index + 1, None);
        slots[index] = Some(FdSlot::new(object, cloexec));
        Ok(index)
    }

    pub fn alloc(&self, object: FileObject) -> Result<usize, Errno> {
        self.alloc_slot(0, object, false, MAX_FDS)
    }

    pub fn alloc_with_limit(&self, object: FileObject, limit: usize) -> Result<usize, Errno> {
        self.alloc_slot(0, object, false, limit)
    }

    pub fn alloc_from(&self, min: usize, object: FileObject) -> Result<usize, Errno> {
        self.alloc_slot(min, object, false, MAX_FDS)
    }

    pub fn set_cloexec(&self, fd: usize, cloexec: bool) -> Result<(), Errno> {
        let mut slots = self.slots.lock();
        let Some(slot) = slots.get_mut(fd).and_then(Option::as_mut) else {
            return Err(Errno::EBADF);
        };
        slot.cloexec = cloexec;
        Ok(())
    }

    pub fn cloexec(&self, fd: usize) -> Result<bool, Errno> {
        let slots = self.slots.lock();
        let Some(slot) = slots.get(fd).and_then(Option::as_ref) else {
            return Err(Errno::EBADF);
        };
        Ok(slot.cloexec)
    }

    pub fn get(&self, fd: usize) -> Option<FileObject> {
        self.slots
            .lock()
            .get(fd)?
            .as_ref()
            .map(|slot| slot.object.clone())
    }

    /// Clones a prefix of fd slots under one slot-table lock for poll/select.
    pub fn snapshot(&self, max: usize) -> Vec<Option<FileObject>> {
        let slots = self.slots.lock();
        let len = core::cmp::min(max, slots.len());
        let mut out = Vec::with_capacity(max);
        out.extend(
            slots[..len]
                .iter()
                .map(|slot| slot.as_ref().map(|slot| slot.object.clone())),
        );
        out.resize_with(max, || None);
        out
    }

    fn set_slot(
        &self,
        fd: usize,
        object: FileObject,
        cloexec: bool,
    ) -> Result<Option<FileObject>, Errno> {
        if fd >= MAX_FDS {
            return Err(Errno::EBADF);
        }
        let mut slots = self.slots.lock();
        if slots.len() <= fd {
            let needed = fd + 1 - slots.len();
            slots.try_reserve(needed).map_err(|_| Errno::ENOMEM)?;
            slots.resize(fd + 1, None);
        }
        Ok(slots[fd]
            .replace(FdSlot::new(object, cloexec))
            .map(|slot| slot.object))
    }

    /// Installs `object` at `fd` with `FD_CLOEXEC` cleared, returning the replaced slot if any.
    pub fn set(&self, fd: usize, object: FileObject) -> Result<Option<FileObject>, Errno> {
        self.set_slot(fd, object, false)
    }

    pub fn close(&self, fd: usize) -> Option<FileObject> {
        self.slots
            .lock()
            .get_mut(fd)?
            .take()
            .map(|slot| slot.object)
    }

    pub fn drain(&self) -> Vec<FileObject> {
        self.slots
            .lock()
            .drain(..)
            .flatten()
            .map(|slot| slot.object)
            .collect()
    }

    pub fn take_cloexec(&self) -> Vec<FileObject> {
        let mut slots = self.slots.lock();
        let mut closed = Vec::new();
        for slot in slots.iter_mut() {
            if slot.as_ref().is_some_and(|entry| entry.cloexec) {
                if let Some(entry) = slot.take() {
                    closed.push(entry.object);
                }
            }
        }
        closed
    }

    pub fn has_writer(&self, id: usize) -> bool {
        self.slots
            .lock()
            .iter()
            .flatten()
            .any(|slot| slot.object.matches_pipe_writer(id))
    }

    pub fn has_reader(&self, id: usize) -> bool {
        self.slots
            .lock()
            .iter()
            .flatten()
            .any(|slot| slot.object.matches_pipe_reader(id))
    }
}

fn nofile_limit_of(proc: &crate::task::process::Process) -> usize {
    let limit = proc.rlimits[crate::task::process::RLIMIT_NOFILE].0;
    if limit >= MAX_FDS as u64 {
        MAX_FDS
    } else {
        limit as usize
    }
}

pub(crate) fn alloc_in(
    proc: &mut crate::task::process::Process,
    object: FileObject,
    cloexec: bool,
) -> Result<usize, Errno> {
    let limit = nofile_limit_of(proc);
    proc.fds.alloc_slot(0, object, cloexec, limit)
}

pub fn current_object(fd: usize) -> Result<FileObject, Errno> {
    with_current_process(|proc| proc.fds.get(fd))
        .flatten()
        .ok_or(Errno::EBADF)
}

pub fn alloc_current(object: FileObject) -> Result<usize, Errno> {
    with_current_process(|proc| {
        let limit = nofile_limit_of(proc);
        proc.fds.alloc_with_limit(object, limit)
    })
    .ok_or(Errno::EBADF)?
}

pub fn set_cloexec_current(fd: usize, cloexec: bool) -> Result<(), Errno> {
    with_current_process(|proc| proc.fds.set_cloexec(fd, cloexec)).ok_or(Errno::EBADF)?
}

pub fn cloexec_current(fd: usize) -> Result<bool, Errno> {
    with_current_process(|proc| proc.fds.cloexec(fd)).ok_or(Errno::EBADF)?
}

pub fn set_times_current(
    fd: usize,
    atime: Option<TimeSpec>,
    mtime: Option<TimeSpec>,
) -> SyscallResult {
    let object = current_object(fd)?;
    match object {
        FileObject::File(desc) | FileObject::Dir(desc) => desc.set_times(atime, mtime)?,
        _ => {}
    }
    Ok(0)
}

pub fn close_current(fd: usize) -> SyscallResult {
    let object = with_current_process(|proc| proc.fds.close(fd))
        .flatten()
        .ok_or(Errno::EBADF)?;
    let mut events = CloseEvents::default();
    events.record(&object);
    events.wake();
    Ok(0)
}

pub fn dup_current(old: usize) -> Result<usize, Errno> {
    let object = current_object(old)?;
    with_current_process(|proc| {
        let limit = nofile_limit_of(proc);
        proc.fds.alloc_with_limit(object, limit)
    })
    .ok_or(Errno::EBADF)?
}

pub fn dup3_current(old: usize, new: usize) -> Result<usize, Errno> {
    let object = current_object(old)?;
    if old == new {
        return Ok(new);
    }
    let replaced = with_current_process(|proc| proc.fds.set(new, object)).ok_or(Errno::EBADF)??;
    if let Some(replaced) = replaced {
        let mut events = CloseEvents::default();
        events.record(&replaced);
        events.wake();
    }
    Ok(new)
}

pub fn fcntl_current(fd: usize, cmd: usize, arg: usize) -> SyscallResult {
    let object = current_object(fd)?;
    match cmd {
        0 | 1030 => {
            let cloexec = cmd == 1030;
            let new_fd = with_current_process(|proc| {
                let limit = nofile_limit_of(proc);
                proc.fds.alloc_slot(arg, object, cloexec, limit)
            })
            .ok_or(Errno::EBADF)??;
            Ok(new_fd as isize)
        }
        1 => Ok(if cloexec_current(fd)? {
            FD_CLOEXEC as isize
        } else {
            0
        }),
        2 => {
            set_cloexec_current(fd, arg & FD_CLOEXEC != 0)?;
            Ok(0)
        }
        3 => Ok(match &object {
            FileObject::File(desc) => desc.flags() as isize,
            FileObject::Socket(token) => crate::net::api::socket_fcntl_flags(*token),
            FileObject::SocketPair { flags, .. } => flags.load(Ordering::Relaxed) as isize,
            _ => 0,
        }),
        4 => {
            match &object {
                FileObject::File(desc) => desc.set_flags(arg),
                FileObject::Socket(token) => {
                    let access = crate::net::api::socket_fcntl_flags(*token) as usize & 0x3;
                    crate::net::api::socket_set_flags(*token, access | (arg & !0x3));
                }
                FileObject::SocketPair { flags, .. } => {
                    let access = flags.load(Ordering::Relaxed) & 0x3;
                    flags.store(access | (arg & !0x3), Ordering::Relaxed);
                }
                _ => {}
            }
            Ok(0)
        }
        _ => Ok(0),
    }
}

/// File mode, link count, size, inode, device path, and timestamps for `fstat`-style queries.
pub struct FdStat {
    pub mode: u32,
    pub nlink: u32,
    pub size: u64,
    pub inode: u64,
    pub source_path: Option<String>,
    pub atime: TimeSpec,
    pub mtime: TimeSpec,
    pub ctime: TimeSpec,
}

pub fn stat_current(fd: usize) -> Result<FdStat, Errno> {
    match current_object(fd)? {
        FileObject::Stdin | FileObject::Stdout | FileObject::Stderr => Ok(FdStat {
            mode: 0o020666,
            nlink: 1,
            size: 0,
            inode: 0,
            source_path: None,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        }),
        FileObject::PipeRead(_) | FileObject::PipeWrite(_) => Ok(FdStat {
            mode: 0o010600,
            nlink: 1,
            size: 0,
            inode: 0,
            source_path: None,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        }),
        FileObject::Socket(_) | FileObject::SocketPair { .. } => Ok(FdStat {
            mode: 0o140777,
            nlink: 1,
            size: 0,
            inode: 0,
            source_path: None,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        }),
        FileObject::Dir(desc) | FileObject::File(desc) => {
            let meta = desc.metadata()?;
            Ok(FdStat {
                mode: meta.mode,
                nlink: meta.nlink,
                size: meta.size,
                inode: meta.inode,
                source_path: Some(desc.source_path()),
                atime: meta.atime,
                mtime: meta.mtime,
                ctime: meta.ctime,
            })
        }
    }
}

pub fn lseek_current(fd: usize, offset: isize, whence: usize) -> SyscallResult {
    match current_object(fd)? {
        FileObject::File(desc) => desc.lseek(offset, whence),
        FileObject::Dir(desc) => Ok(desc.offset() as isize),
        _ => Err(Errno::EINVAL),
    }
}

pub fn pread_current(fd: usize, offset: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let FileObject::File(desc) = current_object(fd)? else {
        return Err(Errno::EBADF);
    };
    Ok(desc.pread(offset, addr, len)? as isize)
}

pub fn pwrite_current(fd: usize, offset: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let FileObject::File(desc) = current_object(fd)? else {
        return Err(Errno::EBADF);
    };
    Ok(desc.pwrite(offset, addr, len)? as isize)
}

pub fn ftruncate_current(fd: usize, len: usize) -> SyscallResult {
    let FileObject::File(desc) = current_object(fd)? else {
        return Err(Errno::EINVAL);
    };
    if !desc.writable() {
        return Err(Errno::EBADF);
    }
    desc.truncate(len)?;
    Ok(0)
}

pub fn read_current(fd: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let object = current_object(fd)?;
    match object {
        FileObject::Stdin => Ok(0),
        FileObject::Stdout | FileObject::Stderr | FileObject::Dir(_) | FileObject::PipeWrite(_) => {
            Err(Errno::EBADF)
        }
        FileObject::File(desc) => desc.read_at(addr, len).map(|count| count as isize),
        FileObject::PipeRead(id) => read_pipe(id, addr, len, false),
        FileObject::SocketPair { read_id, flags, .. } => read_pipe(
            read_id,
            addr,
            len,
            flags.load(Ordering::Relaxed) & O_NONBLOCK != 0,
        ),
        FileObject::Socket(token) => crate::net::api::socket_read(token, addr.as_usize(), len),
    }
}

pub fn write_current(fd: usize, addr: UserAddr, len: usize) -> SyscallResult {
    let object = current_object(fd)?;
    match object {
        FileObject::Stdout | FileObject::Stderr => write_console(addr, len),
        FileObject::File(desc) => desc.write_at(addr, len).map(|count| count as isize),
        FileObject::PipeWrite(id) => write_pipe(id, addr, len, false),
        FileObject::SocketPair {
            write_id, flags, ..
        } => write_pipe(
            write_id,
            addr,
            len,
            flags.load(Ordering::Relaxed) & O_NONBLOCK != 0,
        ),
        FileObject::Socket(token) => crate::net::api::socket_write(token, addr.as_usize(), len),
        FileObject::Stdin | FileObject::Dir(_) | FileObject::PipeRead(_) => Err(Errno::EBADF),
    }
}

fn read_pipe(id: usize, addr: UserAddr, len: usize, nonblock: bool) -> SyscallResult {
    use crate::fs::fs_impls::mem::PIPE_CAPACITY;
    let want = core::cmp::min(len, PIPE_CAPACITY);
    if want == 0 {
        return Ok(0);
    }
    let count = if want <= 256 {
        let mut stack = [0u8; 256];
        let count = with_vfs(|vfs| vfs.pipe_read(id, &mut stack[..want]))
            .flatten()
            .ok_or(Errno::EBADF)?;
        copy_to_user(addr, &stack[..count])?;
        count
    } else {
        let mut buf = vec![0u8; want];
        let count = with_vfs(|vfs| vfs.pipe_read(id, &mut buf))
            .flatten()
            .ok_or(Errno::EBADF)?;
        copy_to_user(addr, &buf[..count])?;
        count
    };
    if count == 0 {
        if nonblock {
            return Err(Errno::EAGAIN);
        }
        let _ = wait_pipe_read(id, addr, len);
        return Ok(0);
    }
    wake_pipe_writers(id);
    Ok(count as isize)
}

fn write_pipe(id: usize, addr: UserAddr, len: usize, nonblock: bool) -> SyscallResult {
    let mut total = 0usize;
    let mut chunk = [0u8; 4096];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_from_user(va, &mut chunk[..want])?;
        let count = with_vfs(|vfs| vfs.pipe_write(id, &chunk[..want]))
            .flatten()
            .ok_or(Errno::EBADF)?;
        if count == 0 {
            if total == 0 {
                if nonblock {
                    return Err(Errno::EAGAIN);
                }
                if wait_pipe_write(id) {
                    return Ok(0);
                }
                return Err(Errno::EPIPE);
            }
            break;
        }
        total += count;
    }
    if total > 0 {
        wake_pipe_readers(id);
        crate::task::process::request_resched();
    }
    Ok(total as isize)
}

fn write_console(addr: UserAddr, len: usize) -> SyscallResult {
    let mut total = 0usize;
    let mut chunk = [0u8; 256];
    while total < len {
        let want = core::cmp::min(len - total, chunk.len());
        let va = addr.checked_add(total).ok_or(Errno::EFAULT)?;
        copy_from_user(va, &mut chunk[..want])?;
        ostd::hal::console_write_bytes(&chunk[..want]);
        total += want;
    }
    crate::task::process::suppress_resched();
    Ok(total as isize)
}

fn pipe_poll(id: usize) -> Option<PipePoll> {
    with_vfs(|vfs| vfs.pipe_poll(id)).flatten()
}

fn pipe_select_readable(id: usize) -> bool {
    pipe_poll(id).is_some_and(|poll| poll.readable) || !has_pipe_writer(id)
}

fn pipe_select_writable(id: usize) -> bool {
    !has_pipe_reader(id) || pipe_poll(id).is_some_and(|poll| poll.writable)
}

/// Computes `poll` revents for one descriptor.
pub fn poll_revents(object: &FileObject, events: u16) -> u16 {
    match object {
        FileObject::PipeRead(id) => {
            let Some(poll) = pipe_poll(*id) else {
                return POLLNVAL;
            };
            let mut rev = 0;
            if events & POLLIN != 0 && poll.readable {
                rev |= POLLIN;
            }
            if !has_pipe_writer(*id) {
                rev |= POLLHUP;
            }
            rev
        }
        FileObject::PipeWrite(id) => {
            let Some(poll) = pipe_poll(*id) else {
                return POLLNVAL;
            };
            if !has_pipe_reader(*id) {
                return POLLERR;
            }
            if events & POLLOUT != 0 && poll.writable {
                POLLOUT
            } else {
                0
            }
        }
        FileObject::SocketPair {
            read_id, write_id, ..
        } => {
            let Some(read_poll) = pipe_poll(*read_id) else {
                return POLLNVAL;
            };
            let mut rev = 0;
            if events & POLLIN != 0 && read_poll.readable {
                rev |= POLLIN;
            }
            if !has_pipe_writer(*read_id) {
                rev |= POLLHUP;
            }
            if !has_pipe_reader(*write_id) {
                rev |= POLLERR;
            } else if events & POLLOUT != 0
                && pipe_poll(*write_id).is_some_and(|poll| poll.writable)
            {
                rev |= POLLOUT;
            }
            rev
        }
        FileObject::Socket(token) => {
            let (read_ready, write_ready) = crate::net::api::socket_select_ready(
                *token,
                events & POLLIN != 0,
                events & POLLOUT != 0,
            );
            let mut rev = 0;
            if read_ready {
                rev |= POLLIN;
            }
            if write_ready {
                rev |= POLLOUT;
            }
            rev
        }
        _ => events & (POLLIN | POLLOUT),
    }
}

/// Computes `select` read/write readiness for one descriptor.
pub fn select_ready(object: &FileObject, want_read: bool, want_write: bool) -> (bool, bool) {
    match object {
        FileObject::PipeRead(id) => (want_read && pipe_select_readable(*id), false),
        FileObject::PipeWrite(id) => (false, want_write && pipe_select_writable(*id)),
        FileObject::SocketPair {
            read_id, write_id, ..
        } => (
            want_read && pipe_select_readable(*read_id),
            want_write && pipe_select_writable(*write_id),
        ),
        FileObject::Socket(token) => {
            crate::net::api::socket_select_ready(*token, want_read, want_write)
        }
        _ => (want_read, want_write),
    }
}
