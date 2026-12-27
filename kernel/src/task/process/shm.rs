//! System V shared memory segments.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use ostd::mm::{FrameTracker, PAGE_SIZE, UserAddr, UserPerm};
use ostd::sync::Mutex;

use crate::syscall::{Errno, SyscallResult};

use super::mmap::MAX_SINGLE_ALLOC_BYTES;
use super::shared_space::SharedSpace;
use super::with_current_process;

const SHM_IPC_CREAT: usize = 0o1000;
const SHM_IPC_RMID: usize = 0;
const SHM_RDONLY: usize = 0o10000;

struct ShmSegment {
    key: i32,
    size: usize,
    frames: Vec<Arc<FrameTracker>>,
}

struct ShmTable {
    next_id: i32,
    segments: BTreeMap<i32, ShmSegment>,
}

static SHM_TABLE: spin::Lazy<Mutex<ShmTable>> = spin::Lazy::new(|| {
    Mutex::new(ShmTable {
        next_id: 1,
        segments: BTreeMap::new(),
    })
});

pub fn shmget(key: i32, size: usize, flags: usize) -> SyscallResult {
    let size = size
        .checked_add(PAGE_SIZE - 1)
        .map(|value| value & !(PAGE_SIZE - 1))
        .ok_or(Errno::EINVAL)?;
    if size == 0 {
        return Err(Errno::EINVAL);
    }
    if size > MAX_SINGLE_ALLOC_BYTES {
        return Err(Errno::ENOMEM);
    }
    let mut table = SHM_TABLE.lock();
    if key != 0 {
        if let Some((&id, segment)) = table.segments.iter().find(|(_, seg)| seg.key == key) {
            if segment.size < size {
                return Err(Errno::EINVAL);
            }
            return Ok(id as isize);
        }
        if flags & SHM_IPC_CREAT == 0 {
            return Err(Errno::ENOENT);
        }
    }
    let pages = size / PAGE_SIZE;
    let mut frames = Vec::new();
    frames.try_reserve(pages).map_err(|_| Errno::ENOMEM)?;
    for _ in 0..pages {
        let Some(frame) = FrameTracker::alloc_zeroed(1) else {
            return Err(Errno::ENOMEM);
        };
        frames.push(Arc::new(frame));
    }
    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1).max(1);
    table.segments.insert(id, ShmSegment { key, size, frames });
    Ok(id as isize)
}

pub fn shmat(shmid: i32, shmaddr: UserAddr, flags: usize) -> SyscallResult {
    let frames = {
        let table = SHM_TABLE.lock();
        let Some(segment) = table.segments.get(&shmid) else {
            return Err(Errno::EINVAL);
        };
        segment.frames.clone()
    };
    let perm = if flags & SHM_RDONLY != 0 {
        UserPerm::READ
    } else {
        UserPerm::READ | UserPerm::WRITE
    };
    let space = with_current_process(|proc| proc.space.as_ref().map(SharedSpace::share))
        .flatten()
        .ok_or(Errno::EFAULT)?;
    space.attach_shared(&frames, perm, shmaddr)
}

pub fn shmdt(addr: UserAddr) -> SyscallResult {
    let space = with_current_process(|proc| proc.space.as_ref().map(SharedSpace::share))
        .flatten()
        .ok_or(Errno::EINVAL)?;
    space.detach_shared(addr)
}

pub fn shmctl(shmid: i32, cmd: usize) -> SyscallResult {
    if cmd != SHM_IPC_RMID {
        return Err(Errno::EINVAL);
    }
    let mut table = SHM_TABLE.lock();
    if table.segments.remove(&shmid).is_some() {
        Ok(0)
    } else {
        Err(Errno::EINVAL)
    }
}
