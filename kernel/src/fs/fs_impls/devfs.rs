//! Minimal devtmpfs providing `/dev/null`, `/dev/zero`, and RTC paths.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::fs::vfs::{FileMeta, PipePoll, TimeSpec, Vfs};

static URANDOM_COUNTER: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);

fn fill_random(out: &mut [u8]) {
    let mut state = crate::hal::current_time_us()
        ^ URANDOM_COUNTER
            .fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed)
            .wrapping_mul(0xbf58_476d_1ce4_e5b9);
    if state == 0 {
        state = 0x2545_f491_4f6c_dd1d;
    }
    for chunk in out.chunks_mut(8) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        for (slot, byte) in chunk.iter_mut().zip(state.to_le_bytes()) {
            *slot = byte;
        }
    }
}

pub struct DevFs;

const DEV_DIRS: &[&str] = &["/dev", "/dev/misc"];
const DEV_RTC_PATHS: &[&str] = &["/dev/misc/rtc", "/dev/rtc", "/dev/rtc0"];

fn is_device(path: &str) -> bool {
    matches!(
        path,
        "/dev/null"
            | "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
            | "/dev/tty"
            | "/dev/console"
            | "/dev/cpu_dma_latency"
    ) || DEV_RTC_PATHS.contains(&path)
}

fn inode_for(path: &str) -> u64 {
    match path {
        "/dev" => 0x20000,
        "/dev/misc" => 0x20001,
        "/dev/null" => 0x20002,
        "/dev/zero" => 0x20003,
        "/dev/tty" => 0x20004,
        "/dev/console" => 0x20005,
        "/dev/rtc" => 0x20006,
        "/dev/rtc0" => 0x20007,
        "/dev/misc/rtc" => 0x20008,
        "/dev/random" => 0x20009,
        "/dev/urandom" => 0x2000a,
        "/dev/cpu_dma_latency" => 0x2000b,
        _ => 0,
    }
}

impl Vfs for DevFs {
    fn exists(&self, path: &str) -> bool {
        DEV_DIRS.contains(&path) || is_device(path)
    }

    fn is_dir(&self, path: &str) -> bool {
        DEV_DIRS.contains(&path)
    }

    fn metadata(&self, path: &str) -> Option<FileMeta> {
        if self.is_dir(path) {
            return Some(FileMeta {
                inode: inode_for(path),
                size: 0,
                mode: 0o040555,
                nlink: 2,
                atime: TimeSpec::default(),
                mtime: TimeSpec::default(),
                ctime: TimeSpec::default(),
            });
        }
        if !is_device(path) {
            return None;
        }
        Some(FileMeta {
            inode: inode_for(path),
            size: 0,
            mode: 0o020666,
            nlink: 1,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        })
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        if is_device(path) {
            Some(Vec::new())
        } else {
            None
        }
    }

    fn create_file(&mut self, _path: &str) -> bool {
        false
    }

    fn mkdir(&mut self, _path: &str) -> bool {
        false
    }

    fn unlink(&mut self, _path: &str) -> Option<(Vec<u8>, FileMeta)> {
        None
    }

    fn write_at(&mut self, path: &str, _offset: usize, data: &[u8]) -> Option<usize> {
        if is_device(path) {
            Some(data.len())
        } else {
            None
        }
    }

    fn truncate(&mut self, path: &str, _len: usize) -> bool {
        is_device(path)
    }

    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        match path {
            "/dev/null" | "/dev/tty" | "/dev/console" | "/dev/cpu_dma_latency" => Some(0),
            "/dev/zero" => {
                out.fill(0);
                Some(out.len())
            }
            "/dev/random" | "/dev/urandom" => {
                let _ = offset;
                fill_random(out);
                Some(out.len())
            }
            _ if DEV_RTC_PATHS.contains(&path) => {
                let _ = offset;
                Some(0)
            }
            _ => None,
        }
    }

    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        match path {
            "/dev" => Some(vec![
                ("null".to_string(), false),
                ("zero".to_string(), false),
                ("random".to_string(), false),
                ("urandom".to_string(), false),
                ("tty".to_string(), false),
                ("console".to_string(), false),
                ("rtc".to_string(), false),
                ("rtc0".to_string(), false),
                ("misc".to_string(), true),
                ("shm".to_string(), true),
                ("cpu_dma_latency".to_string(), false),
            ]),
            "/dev/misc" => Some(vec![("rtc".to_string(), false)]),
            _ => None,
        }
    }

    fn create_pipe(&mut self) -> usize {
        0
    }

    fn pipe_write(&mut self, _id: usize, _data: &[u8]) -> Option<usize> {
        None
    }

    fn pipe_read(&mut self, _id: usize, _out: &mut [u8]) -> Option<usize> {
        None
    }

    fn pipe_poll(&self, _id: usize) -> Option<PipePoll> {
        None
    }
}
