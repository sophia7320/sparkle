use crate::fs::vfs::{PipePoll, with_vfs};
use crate::task::process::{has_pipe_reader, has_pipe_writer};

use super::table::FileObject;
use super::{POLLERR, POLLHUP, POLLIN, POLLNVAL, POLLOUT};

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
