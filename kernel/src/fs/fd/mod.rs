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

mod description;
mod pipe;
mod poll;
mod syscalls;
mod table;

pub use description::{FileDescription, detach_path, has_open_path, rename_path};
pub use poll::{poll_revents, select_ready};
pub(crate) use syscalls::alloc_in;
pub use syscalls::{
    FdStat, alloc_current, cloexec_current, close_current, current_object, dup_current,
    dup3_current, fcntl_current, ftruncate_current, lseek_current, pread_current, pwrite_current,
    read_current, set_cloexec_current, set_times_current, stat_current, write_current,
};
pub use table::{CloseEvents, FdTable, FileObject, pipe_has_reader, pipe_has_writer};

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

pub(super) fn copy_to_user(
    addr: ostd::mm::UserAddr,
    data: &[u8],
) -> Result<(), crate::syscall::Errno> {
    crate::mm::copy_to_user(addr, data)
}

pub(super) fn copy_from_user(
    addr: ostd::mm::UserAddr,
    data: &mut [u8],
) -> Result<(), crate::syscall::Errno> {
    crate::mm::copy_from_user(addr, data)
}
