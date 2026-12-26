//! Minimal devtmpfs providing `/dev/null`, `/dev/zero`, and RTC paths.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::fs::vfs::{FileMeta, Vfs};

pub struct DevFs;

const DEV_DIRS: &[&str] = &["/dev", "/dev/misc"];
const DEV_RTC_PATHS: &[&str] = &["/dev/misc/rtc", "/dev/rtc", "/dev/rtc0"];

fn is_device(path: &str) -> bool {
    matches!(
        path,
        "/dev/null" | "/dev/zero" | "/dev/tty" | "/dev/console"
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

    fn unlink(&mut self, _path: &str) -> bool {
        false
    }

    fn write_at(&mut self, path: &str, _offset: usize, data: &[u8]) -> Option<usize> {
        if is_device(path) {
            Some(data.len())
        } else {
            None
        }
    }

    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        match path {
            "/dev/null" | "/dev/tty" | "/dev/console" => Some(0),
            "/dev/zero" => {
                out.fill(0);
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
                ("tty".to_string(), false),
                ("console".to_string(), false),
                ("rtc".to_string(), false),
                ("rtc0".to_string(), false),
                ("misc".to_string(), true),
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
}
