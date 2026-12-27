//! Minimal procfs exposing mount, memory, uptime, and process metadata.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::fs::vfs::{FileMeta, PipePoll, TimeSpec, Vfs};
use crate::task::process::{ProcInfo, current_pid_value, process_exists, process_snapshot};

pub struct ProcFs;

const MOUNTS: &[u8] =
    b"/dev/root / ext4 rw 0 0\nproc /proc proc rw 0 0\ndevtmpfs /dev devtmpfs rw 0 0\n";
const MEMINFO: &[u8] = b"MemTotal:       262144 kB\nMemFree:        131072 kB\nMemAvailable:   131072 kB\nBuffers:             0 kB\nCached:              0 kB\nSReclaimable:        0 kB\nSwapTotal:           0 kB\nSwapFree:            0 kB\n";

fn meminfo() -> Vec<u8> {
    MEMINFO.to_vec()
}

fn uptime() -> Vec<u8> {
    let seconds = crate::hal::current_time_ms() / 1000;
    format!("{}.00 {}.00\n", seconds, seconds).into_bytes()
}

fn pid_file(pid: usize, file: &str) -> Option<Vec<u8>> {
    let info = process_snapshot()
        .into_iter()
        .find(|proc| proc.pid == pid)?;
    match file {
        "stat" => Some(stat_content(&info).into_bytes()),
        "status" => Some(status_content(&info).into_bytes()),
        "cmdline" => Some(cmdline_content(&info)),
        _ => None,
    }
}

fn stat_content(proc: &ProcInfo) -> String {
    format!(
        "{} ({}) {} {} 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
        proc.pid, proc.comm, proc.state, proc.ppid
    )
}

fn status_content(proc: &ProcInfo) -> String {
    format!(
        "Name:\t{}\nState:\t{}\nTgid:\t{}\nPid:\t{}\nPPid:\t{}\nUid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\nThreads:\t1\nVmSize:\t0 kB\nVmRSS:\t0 kB\n",
        proc.comm, proc.state, proc.pid, proc.pid, proc.ppid
    )
}

fn cmdline_content(proc: &ProcInfo) -> Vec<u8> {
    let mut bytes = proc.comm.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

fn parse_pid(path: &str) -> Option<(usize, Option<&str>)> {
    let rest = path.strip_prefix("/proc/")?;
    if rest.is_empty() {
        return None;
    }
    let mut parts = rest.split('/');
    let first = parts.next()?;
    let pid = if first == "self" {
        current_pid_value()?
    } else {
        first.parse().ok()?
    };
    let file = parts.next();
    if parts.next().is_some() {
        return None;
    }
    Some((pid, file))
}

fn content(path: &str) -> Option<Vec<u8>> {
    match path {
        "/proc/mounts" => Some(MOUNTS.to_vec()),
        "/proc/meminfo" => Some(meminfo()),
        "/proc/uptime" => Some(uptime()),
        _ => {
            let (pid, file) = parse_pid(path)?;
            file.and_then(|file| pid_file(pid, file))
        }
    }
}

fn is_pid_dir(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/proc/") else {
        return false;
    };
    if rest.is_empty() || rest.contains('/') {
        return false;
    }
    let pid = if rest == "self" {
        let Some(pid) = current_pid_value() else {
            return false;
        };
        pid
    } else {
        let Ok(pid) = rest.parse::<usize>() else {
            return false;
        };
        pid
    };
    process_exists(pid)
}

fn inode_for(path: &str) -> u64 {
    match path {
        "/proc" => 1,
        "/proc/mounts" => 2,
        "/proc/meminfo" => 3,
        "/proc/uptime" => 4,
        _ => {
            let (pid, file) = parse_pid(path).unwrap_or((0, None));
            let slot = match file {
                Some("stat") => 1,
                Some("status") => 2,
                Some("cmdline") => 3,
                _ => 0,
            };
            0x10000 + (pid as u64) * 8 + slot
        }
    }
}

fn slice_at(data: &[u8], offset: usize, out: &mut [u8]) -> usize {
    if offset >= data.len() {
        return 0;
    }
    let count = core::cmp::min(data.len() - offset, out.len());
    out[..count].copy_from_slice(&data[offset..offset + count]);
    count
}

impl Vfs for ProcFs {
    fn exists(&self, path: &str) -> bool {
        path == "/proc"
            || matches!(path, "/proc/mounts" | "/proc/meminfo" | "/proc/uptime")
            || is_pid_dir(path)
            || content(path).is_some()
    }

    fn is_dir(&self, path: &str) -> bool {
        path == "/proc" || is_pid_dir(path)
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
        let data = content(path)?;
        Some(FileMeta {
            inode: inode_for(path),
            size: data.len() as u64,
            mode: 0o100444,
            nlink: 1,
            atime: TimeSpec::default(),
            mtime: TimeSpec::default(),
            ctime: TimeSpec::default(),
        })
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        content(path)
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

    fn write_at(&mut self, _path: &str, _offset: usize, _data: &[u8]) -> Option<usize> {
        None
    }

    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize> {
        let data = content(path)?;
        Some(slice_at(&data, offset, out))
    }

    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>> {
        if path == "/proc" {
            let mut entries = vec![
                ("mounts".to_string(), false),
                ("meminfo".to_string(), false),
                ("uptime".to_string(), false),
            ];
            for info in process_snapshot() {
                entries.push((info.pid.to_string(), true));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            entries.dedup_by(|a, b| a.0 == b.0);
            return Some(entries);
        }
        let (pid, file) = parse_pid(path)?;
        if file.is_some() || !process_exists(pid) {
            return None;
        }
        Some(vec![
            ("stat".to_string(), false),
            ("status".to_string(), false),
            ("cmdline".to_string(), false),
        ])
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
