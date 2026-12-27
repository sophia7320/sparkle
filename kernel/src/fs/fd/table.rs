use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::AtomicUsize;
use ostd::sync::Mutex;

use crate::syscall::Errno;
use crate::task::process::{has_pipe_writer, wake_pipe_readers, wake_pipe_writers};

use super::MAX_FDS;
use super::description::FileDescription;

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

/// Global live endpoint counts per pipe/socket token: [writers, readers].
static PIPE_ENDPOINTS: Mutex<BTreeMap<usize, [isize; 2]>> = Mutex::new(BTreeMap::new());

fn adjust_endpoint(map: &mut BTreeMap<usize, [isize; 2]>, id: usize, slot: usize, delta: isize) {
    let counts = map.entry(id).or_insert([0, 0]);
    counts[slot] += delta;
    if counts[0] <= 0 && counts[1] <= 0 {
        map.remove(&id);
    }
}

fn adjust_object_endpoints(object: &FileObject, delta: isize) {
    let mut map = PIPE_ENDPOINTS.lock();
    match object {
        FileObject::PipeWrite(id) => adjust_endpoint(&mut map, *id, 0, delta),
        FileObject::PipeRead(id) => adjust_endpoint(&mut map, *id, 1, delta),
        FileObject::Socket(token) => adjust_endpoint(&mut map, *token, 0, delta),
        FileObject::SocketPair {
            read_id, write_id, ..
        } => {
            adjust_endpoint(&mut map, *read_id, 1, delta);
            adjust_endpoint(&mut map, *write_id, 0, delta);
        }
        _ => {}
    }
}

pub fn pipe_has_writer(id: usize) -> bool {
    PIPE_ENDPOINTS
        .lock()
        .get(&id)
        .is_some_and(|counts| counts[0] > 0)
}

pub fn pipe_has_reader(id: usize) -> bool {
    PIPE_ENDPOINTS
        .lock()
        .get(&id)
        .is_some_and(|counts| counts[1] > 0)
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
        for slot in slots.iter().flatten() {
            adjust_object_endpoints(&slot.object, 1);
        }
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

    pub(super) fn alloc_slot(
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
            adjust_object_endpoints(&object, 1);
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
        adjust_object_endpoints(&object, 1);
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
        adjust_object_endpoints(&object, 1);
        let replaced = slots[fd]
            .replace(FdSlot::new(object, cloexec))
            .map(|slot| slot.object);
        drop(slots);
        if let Some(old) = replaced.as_ref() {
            adjust_object_endpoints(old, -1);
        }
        Ok(replaced)
    }

    /// Installs `object` at `fd` with `FD_CLOEXEC` cleared, returning the replaced slot if any.
    pub fn set(&self, fd: usize, object: FileObject) -> Result<Option<FileObject>, Errno> {
        self.set_slot(fd, object, false)
    }

    pub fn close(&self, fd: usize) -> Option<FileObject> {
        let object = self
            .slots
            .lock()
            .get_mut(fd)?
            .take()
            .map(|slot| slot.object);
        if let Some(object) = object.as_ref() {
            adjust_object_endpoints(object, -1);
        }
        object
    }

    pub fn drain(&self) -> Vec<FileObject> {
        let objects: Vec<FileObject> = self
            .slots
            .lock()
            .drain(..)
            .flatten()
            .map(|slot| slot.object)
            .collect();
        for object in &objects {
            adjust_object_endpoints(object, -1);
        }
        objects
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
        for object in &closed {
            adjust_object_endpoints(object, -1);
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
