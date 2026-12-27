//! 文件描述符偏移、关闭事件、detach 与 rename 路径更新的 Verus 证明模型。
//!
//! 对应源码：`kernel/src/fs/fd.rs`
//! - `FileDescription::advance`：`offset.saturating_add(count)`。
//! - `FileDescription::lseek`：目录直接返回当前偏移；普通文件按 whence
//!   `0=SET / 1=CUR / 2=END` 计算 `checked_add`，非法 whence/负值/溢出返回 `EINVAL`。
//! - `read_slice_at` / `write_slice_at`：detached 数据读写切片边界与增长。
//! - `FileObject::record_close` / `CloseEvents::record`/`append`/`wake`：
//!   pipe 读端关闭唤醒写端、写端关闭唤醒读端、SocketPair 双向唤醒、
//!   Socket token 加入 net cleanup 列表；`wake` 会 drain 清空列表。
//! - `detach_path`：`nlink = meta.nlink.saturating_sub(1)`，仅把匹配路径的
//!   `Path` 目标切换为共享 `Detached`。
//! - `rename_path` 的路径前缀替换规则（组件序列抽象）。
//!
//! 模型不建模 `Mutex`/`Arc` 锁与引用计数、实际用户态 copy、VFS 读写内容。

use vstd::prelude::*;

verus! {

const SEEK_SET: u64 = 0;
const SEEK_CUR: u64 = 1;
const SEEK_END: u64 = 2;
const MAX_OFFSET: u64 = 9223372036854775807; // isize::MAX on 64-bit targets

/// 对应 `offset.saturating_add(count)`。
fn advance_offset(offset: u64, count: u64) -> (next: u64)
    ensures
        next == if (offset as int) + (count as int) <= u64::MAX as int {
            (offset + count) as u64
        } else {
            u64::MAX
        },
        next >= offset,
        (offset as int) + (count as int) <= u64::MAX as int ==> next == offset + count,
        (offset as int) + (count as int) > u64::MAX as int ==> next == u64::MAX,
{
    if offset > u64::MAX - count {
        u64::MAX
    } else {
        offset + count
    }
}

/// 对应 `checked_add` 的有符号偏移加法（64 位目标 `isize`）。
fn checked_add_i64(a: i64, b: i64) -> (res: Option<i64>)
    ensures
        match res {
            Some(value) => value as int == a as int + b as int && (i64::MIN as int) <= value as int
                && (value as int) <= (i64::MAX as int),
            None => (a as int) + (b as int) < (i64::MIN as int) || (a as int) + (b as int)
                > (i64::MAX as int),
        },
{
    if b > 0 {
        if a > i64::MAX - b {
            return None;
        }
    } else if b < 0 {
        if a < i64::MIN - b {
            return None;
        }
    }
    Some(a + b)
}

/// 对应 `FileDescription::lseek` 的偏移计算（目录分支与 whence 校验）。
fn lseek_model(
    is_dir: bool,
    current: i64,
    size: i64,
    offset: i64,
    whence: u64,
) -> (res: Result<i64, ()>)
    requires
        current >= 0,
        size >= 0,
    ensures
        match res {
            Ok(next) => {
                next >= 0 && (is_dir || whence <= 2) && (is_dir ==> next == current) && (!is_dir
                    && whence == 0 ==> next == offset) && (!is_dir && whence == 1 ==> (next as int)
                    == (current as int) + (offset as int)) && (!is_dir && whence == 2 ==> (next
                    as int) == (size as int) + (offset as int))
            },
            Err(()) => {
                !is_dir && (whence > 2 || (!is_dir && whence == 0 && offset < 0) || (!is_dir
                    && whence == 1 && ((offset < 0 && (current as int) + (offset as int) < 0) || (
                offset > 0 && (current as int) + (offset as int) > (i64::MAX as int)))) || (
                !is_dir && whence == 2 && ((offset < 0 && (size as int) + (offset as int) < 0)
                    || (offset > 0 && (size as int) + (offset as int) > (i64::MAX as int)))))
            },
        },
{
    if is_dir {
        return Ok(current);
    }
    let base: i64 = match whence {
        0 => offset,
        1 => {
            let Some(next) = checked_add_i64(current, offset) else {
                return Err(());
            };
            next
        }
        2 => {
            let Some(next) = checked_add_i64(size, offset) else {
                return Err(());
            };
            next
        }
        _ => return Err(()),
    };
    if base < 0 {
        return Err(());
    }
    Ok(base)
}

/// 对应 `read_slice_at` 单次可读字节数：`offset >= data_len -> 0`，
/// 否则 `min(len, data_len - offset)`。
fn read_slice_len(data_len: u64, offset: u64, len: u64) -> (total: u64)
    ensures
        total <= len,
        offset >= data_len ==> total == 0,
        offset < data_len ==> total as int == if (len as int) < (data_len as int) - (offset as int)
        {
            len as int
        } else {
            (data_len as int) - (offset as int)
        },
        (offset as int) + (total as int) <= (data_len as int) || total == 0,
{
    if offset >= data_len {
        return 0;
    }
    let available = data_len - offset;
    if len < available {
        len
    } else {
        available
    }
}

/// 对应 `FileDescription::set_times` 在 detached 目标上的时间戳更新。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Timestamps {
    atime: u64,
    mtime: u64,
    ctime: u64,
}

fn set_times_detached(
    times: Timestamps,
    atime: Option<u64>,
    mtime: Option<u64>,
    now: u64,
) -> (updated: Timestamps)
    ensures
        match atime {
            Some(value) => updated.atime == value,
            None => updated.atime == times.atime,
        },
        match mtime {
            Some(value) => updated.mtime == value,
            None => updated.mtime == times.mtime,
        },
        updated.ctime == if atime.is_some() || mtime.is_some() { now } else { times.ctime },
{
    let mut out = times;
    if let Some(value) = atime {
        out.atime = value;
    }
    if let Some(value) = mtime {
        out.mtime = value;
    }
    if atime.is_some() || mtime.is_some() {
        out.ctime = now;
    }
    out
}

/// 对应 `set_times` 的 Path 分支：`vfs.set_times || vfs.exists` 成功，否则 ENOENT。
fn set_times_path_result(set_times_ok: bool, exists: bool) -> (res: Result<(), ()>)
    ensures
        (res == Ok(())) == (set_times_ok || exists),
        (!set_times_ok && !exists) ==> res == Err(()),
        (set_times_ok || exists) ==> res == Ok(()),
{
    if set_times_ok || exists {
        Ok(())
    } else {
        Err(())
    }
}

/// 对应 `read_pipe`/`write_pipe` 零字节分支：`nonblock` 返回 EAGAIN，否则等待。
#[derive(Clone, Copy, PartialEq, Eq)]
enum PipeEmptyAction {
    Eagain,
    Wait,
}

fn pipe_empty_action(nonblock: bool) -> (action: PipeEmptyAction)
    ensures
        nonblock ==> action == PipeEmptyAction::Eagain,
        !nonblock ==> action == PipeEmptyAction::Wait,
{
    if nonblock {
        PipeEmptyAction::Eagain
    } else {
        PipeEmptyAction::Wait
    }
}

/// 对应 `write_console` 完成后无条件调用 `suppress_resched()`。
fn write_console_suppresses_resched(total: u64) -> (suppressed: bool)
    ensures
        suppressed,
{
    let _ = total;
    true
}

/// 对应 `write_pipe` 成功写入后的副作用：`total > 0` 时唤醒读端并
/// `request_resched()`；`total == 0` 时不唤醒、不请求重调度。
fn write_pipe_completion(total: u64) -> (effects: (bool, bool))
    ensures
        effects.0 == (total > 0),
        effects.1 == (total > 0),
{
    if total > 0 {
        (true, true)
    } else {
        (false, false)
    }
}

/// 对应 `write_slice_at` 在 detached 数据上的增长结果：
/// 无溢出时返回 `(total = len, new_len = max(old_len, offset + len))`，
/// 溢出（`offset + total` / `start + want`）返回 `None`。
fn write_slice_grow(old_len: u64, offset: u64, len: u64) -> (res: Option<(u64, u64)>)
    ensures
        match res {
            Some((total, new_len)) => {
                total == len && new_len >= old_len && (new_len as int) >= (offset as int) + (
                len as int) && new_len as int == if (old_len as int) >= (offset as int) + (
                len as int) {
                    old_len as int
                } else {
                    (offset as int) + (len as int)
                }
            },
            None => (offset as int) + (len as int) > u64::MAX as int,
        },
{
    let Some(end) = offset.checked_add(len) else {
        return None;
    };
    let new_len = if end > old_len {
        end
    } else {
        old_len
    };
    Some((len, new_len))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObjectKind {
    Stdin,
    Stdout,
    Stderr,
    File,
    Dir,
    PipeRead(u64),
    PipeWrite(u64),
    SocketPair { read_id: u64, write_id: u64 },
    Socket(u64),
}

/// 对应 `CloseEvents` 的三个唤醒队列。
struct CloseEvents {
    wake_readers: Vec<u64>,
    wake_writers: Vec<u64>,
    net_tokens: Vec<u64>,
}

impl CloseEvents {
    fn new() -> (events: Self)
        ensures
            events.wake_readers@.len() == 0,
            events.wake_writers@.len() == 0,
            events.net_tokens@.len() == 0,
    {
        Self {
            wake_readers: Vec::new(),
            wake_writers: Vec::new(),
            net_tokens: Vec::new(),
        }
    }

    /// 对应 `FileObject::record_close` / `CloseEvents::record`。
    fn record(&mut self, object: ObjectKind)
        ensures
            final(self).wake_readers@.len() as int == old(self).wake_readers@.len() as int + (match object {
                ObjectKind::PipeWrite(_) => 1int,
                ObjectKind::SocketPair { .. } => 1int,
                _ => 0int,
            }),
            final(self).wake_writers@.len() as int == old(self).wake_writers@.len() as int + (match object {
                ObjectKind::PipeRead(_) => 1int,
                ObjectKind::SocketPair { .. } => 1int,
                _ => 0int,
            }),
            final(self).net_tokens@.len() as int == old(self).net_tokens@.len() as int + (match object {
                ObjectKind::Socket(_) => 1int,
                _ => 0int,
            }),
            final(self).wake_readers@.subrange(0, old(self).wake_readers@.len() as int) == old(
                self,
            ).wake_readers@,
            final(self).wake_writers@.subrange(0, old(self).wake_writers@.len() as int) == old(
                self,
            ).wake_writers@,
            final(self).net_tokens@.subrange(0, old(self).net_tokens@.len() as int) == old(
                self,
            ).net_tokens@,
            match object {
                ObjectKind::PipeRead(id) => {
                    final(self).wake_writers@[final(self).wake_writers@.len() - 1] == id
                },
                ObjectKind::PipeWrite(id) => {
                    final(self).wake_readers@[final(self).wake_readers@.len() - 1] == id
                },
                ObjectKind::SocketPair { read_id, write_id } => {
                    final(self).wake_writers@[final(self).wake_writers@.len() - 1] == read_id
                        && final(self).wake_readers@[final(self).wake_readers@.len() - 1]
                            == write_id
                },
                ObjectKind::Socket(token) => {
                    final(self).net_tokens@[final(self).net_tokens@.len() - 1] == token
                },
                _ => true,
            },
    {
        match object {
            ObjectKind::PipeRead(id) => self.wake_writers.push(id),
            ObjectKind::PipeWrite(id) => self.wake_readers.push(id),
            ObjectKind::SocketPair { read_id, write_id } => {
                self.wake_writers.push(read_id);
                self.wake_readers.push(write_id);
            }
            ObjectKind::Socket(token) => self.net_tokens.push(token),
            _ => {}
        }
    }

    /// 对应 `CloseEvents::append`：拼接三个队列。
    fn append(&mut self, other: CloseEvents)
        ensures
            final(self).wake_readers@.len() == old(self).wake_readers@.len()
                + other.wake_readers@.len(),
            final(self).wake_writers@.len() == old(self).wake_writers@.len()
                + other.wake_writers@.len(),
            final(self).net_tokens@.len() == old(self).net_tokens@.len()
                + other.net_tokens@.len(),
    {
        let mut i: usize = 0;
        while i < other.wake_readers.len()
            invariant
                i <= other.wake_readers@.len(),
                self.wake_readers@.len() == old(self).wake_readers@.len() + i,
            decreases other.wake_readers@.len() - i,
        {
            self.wake_readers.push(other.wake_readers[i]);
            i = i + 1;
        }
        let mut i: usize = 0;
        while i < other.wake_writers.len()
            invariant
                i <= other.wake_writers@.len(),
                self.wake_writers@.len() == old(self).wake_writers@.len() + i,
            decreases other.wake_writers@.len() - i,
        {
            self.wake_writers.push(other.wake_writers[i]);
            i = i + 1;
        }
        let mut i: usize = 0;
        while i < other.net_tokens.len()
            invariant
                i <= other.net_tokens@.len(),
                self.net_tokens@.len() == old(self).net_tokens@.len() + i,
            decreases other.net_tokens@.len() - i,
        {
            self.net_tokens.push(other.net_tokens[i]);
            i = i + 1;
        }
    }

    /// 对应 `CloseEvents::wake` 的 drain：清空三个队列。
    fn drain_all(&mut self)
        ensures
            final(self).wake_readers@.len() == 0,
            final(self).wake_writers@.len() == 0,
            final(self).net_tokens@.len() == 0,
    {
        while self.wake_readers.len() > 0
            invariant
                self.wake_readers@.len() > 0 ==> true,
            decreases self.wake_readers@.len(),
        {
            let _ = self.wake_readers.pop();
        }
        while self.wake_writers.len() > 0
            decreases self.wake_writers@.len(),
        {
            let _ = self.wake_writers.pop();
        }
        while self.net_tokens.len() > 0
            decreases self.net_tokens@.len(),
        {
            let _ = self.net_tokens.pop();
        }
    }
}

/// 对应 `detach_path` 中 `meta.nlink.saturating_sub(1)`。
fn detach_nlink(nlink: u32) -> (next: u32)
    ensures
        next == if nlink == 0 { 0 } else { (nlink - 1) as u32 },
        next <= nlink,
{
    if nlink == 0 {
        0
    } else {
        nlink - 1
    }
}

/// 文件描述符目标抽象：路径目标或共享 detached 快照（带原始 source_path id）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileTarget {
    Path(u64),
    Detached { source: u64, data_id: u64 },
}

/// 对应 `detach_path`：仅把 `Path == path` 的目标切换为共享 Detached。
fn detach_target(target: FileTarget, path: u64, data_id: u64) -> (next: FileTarget)
    ensures
        match target {
            FileTarget::Path(current) => (current == path ==> (next
                == FileTarget::Detached { source: path, data_id } && next.source_path() == path
                && !next.is_path())) && (current != path ==> next == target),
            FileTarget::Detached { .. } => next == target,
        },
{
    match target {
        FileTarget::Path(current) => {
            if current == path {
                FileTarget::Detached {
                    source: path,
                    data_id,
                }
            } else {
                target
            }
        }
        FileTarget::Detached { .. } => target,
    }
}

impl FileTarget {
    spec fn is_path(self) -> bool {
        match self {
            FileTarget::Path(_) => true,
            FileTarget::Detached { .. } => false,
        }
    }

    spec fn source_path(self) -> u64 {
        match self {
            FileTarget::Path(path) => path,
            FileTarget::Detached { source, .. } => source,
        }
    }

    spec fn visible_path(self) -> Option<u64> {
        match self {
            FileTarget::Path(path) => Some(path),
            FileTarget::Detached { .. } => None,
        }
    }
}

/// 定理：detach 后 `path()` 返回 None、`source_path()` 保留原路径，
/// 且 nlink 减少不会下溢。
fn verify_detach_semantics() -> (ok: bool)
    ensures
        ok,
{
    let t = FileTarget::Path(7);
    let d = detach_target(t, 7, 99);
    let same = detach_target(FileTarget::Path(8), 7, 99);
    proof {
        assert(d == FileTarget::Detached { source: 7, data_id: 99 });
        assert(d.source_path() == 7);
        assert(d.visible_path() == None);
        assert(same == FileTarget::Path(8));
    }
    let n0 = detach_nlink(0);
    let n1 = detach_nlink(1);
    let n5 = detach_nlink(5);
    proof {
        assert(n0 == 0);
        assert(n1 == 0);
        assert(n5 == 4);
    }
    true
}

/// 对应 `rename_path` 的路径前缀替换（用组件 id 序列抽象路径）。
spec fn rename_components(path: Seq<u64>, old: Seq<u64>, new: Seq<u64>) -> Seq<u64> {
    if path == old {
        new
    } else if old.len() < path.len() && path.subrange(0, old.len() as int) == old {
        new.add(path.subrange(old.len() as int, path.len() as int))
    } else {
        path
    }
}

/// 定理：`rename_path` 只改写 `old` 本身及其 `/` 子路径，其他路径保持原样。
proof fn lemma_rename_path_prefix(
    path: Seq<u64>,
    old: Seq<u64>,
    new: Seq<u64>,
    suffix: Seq<u64>,
)
    requires
        old.len() > 0,
    ensures
        rename_components(old, old, new) == new,
        rename_components(old.add(suffix), old, new) == new.add(suffix),
        (path != old && !(old.len() < path.len() && path.subrange(0, old.len() as int) == old))
            ==> rename_components(path, old, new) == path,
{
    if suffix.len() == 0 {
        assert(old.add(suffix) == old);
        assert(new.add(suffix) == new);
    } else {
        assert(old.add(suffix).len() == old.len() + suffix.len());
        assert(old.len() < old.add(suffix).len());
        assert(old.add(suffix).subrange(0, old.len() as int) == old) by {
            assert forall|i: int| 0 <= i < old.len() implies old.add(suffix)[i] == old[i] by {
                assert(old.add(suffix)[i] == if i < old.len() { old[i] } else {
                    suffix[i - old.len() as int]
                });
            }
            assert(old.add(suffix).subrange(0, old.len() as int) =~= old);
        }
        assert(old.add(suffix) != old);
        assert(new.add(suffix).subrange(0, new.len() as int) == new) by {
            assert forall|i: int| 0 <= i < new.len() implies new.add(suffix)[i] == new[i] by {
                assert(new.add(suffix)[i] == if i < new.len() { new[i] } else {
                    suffix[i - new.len() as int]
                });
            }
            assert(new.add(suffix).subrange(0, new.len() as int) =~= new);
        }
    }
}

/// 定理：close 事件记录的精确映射与 drain 清空。
fn verify_close_events() -> (ok: bool)
    ensures
        ok,
{
    let mut events = CloseEvents::new();
    events.record(ObjectKind::PipeRead(3));
    events.record(ObjectKind::PipeWrite(4));
    events.record(ObjectKind::SocketPair { read_id: 5, write_id: 6 });
    events.record(ObjectKind::Socket(7));
    proof {
        assert(events.wake_readers@.len() == 2);
        assert(events.wake_readers@[0] == 4);
        assert(events.wake_readers@[1] == 6);
        assert(events.wake_writers@.len() == 2);
        assert(events.wake_writers@[0] == 3);
        assert(events.wake_writers@[1] == 5);
        assert(events.net_tokens@.len() == 1);
        assert(events.net_tokens@[0] == 7);
    }
    events.drain_all();
    proof {
        assert(events.wake_readers@.len() == 0);
        assert(events.wake_writers@.len() == 0);
        assert(events.net_tokens@.len() == 0);
    }
    true
}

/// 定理：lseek 的 SET/CUR/END 语义与错误分支。
fn verify_lseek_semantics() -> (ok: bool)
    ensures
        ok,
{
    let set = lseek_model(false, 10, 100, 42, SEEK_SET);
    let cur = lseek_model(false, 10, 100, 15, SEEK_CUR);
    let end = lseek_model(false, 10, 100, (-20), SEEK_END);
    let neg = lseek_model(false, 10, 100, (-11), SEEK_CUR);
    let bad = lseek_model(false, 10, 100, 0, 3);
    let dir = lseek_model(true, 10, 100, 99, 3);
    proof {
        assert(set == Ok(42));
        assert(cur == Ok(25));
        assert(end == Ok(80));
        match neg {
            Ok(next) => {
                assert(next as int == 10 + (-11));
                assert(next >= 0);
                assert(false);
            }
            Err(()) => {}
        }
        match bad {
            Ok(next) => {
                assert(next >= 0);
                assert(3 <= 2);
                assert(false);
            }
            Err(()) => {}
        }
        assert(dir == Ok(10));
    }
    true
}

/// 定理：读写切片边界和 detached 数据增长不溢出；pipe 写入成功触发
/// 唤醒与 request_resched，零字节不触发。
fn verify_slice_bounds() -> (ok: bool)
    ensures
        ok,
{
    let r1 = read_slice_len(100, 30, 500);
    let r2 = read_slice_len(100, 100, 500);
    let w1 = write_slice_grow(10, 5, 20);
    let w2 = write_slice_grow(100, 5, 20);
    let pipe0 = write_pipe_completion(0);
    let pipe1 = write_pipe_completion(7);
    proof {
        assert(r1 == 70);
        assert(r2 == 0);
        assert(w1 == Some((20, 25)));
        assert(w2 == Some((20, 100)));
        assert(pipe0 == (false, false));
        assert(pipe1 == (true, true));
    }
    let before = Timestamps {
        atime: 10,
        mtime: 20,
        ctime: 30,
    };
    let same = set_times_detached(before, None, None, 99);
    let touched = set_times_detached(before, Some(11), None, 99);
    let both = set_times_detached(before, None, Some(22), 99);
    let path_ok = set_times_path_result(false, true);
    let path_err = set_times_path_result(false, false);
    let nb = pipe_empty_action(true);
    let blocking = pipe_empty_action(false);
    let suppressed = write_console_suppresses_resched(17);
    proof {
        assert(same == before);
        assert(touched == Timestamps {
            atime: 11,
            mtime: 20,
            ctime: 99,
        });
        assert(both == Timestamps {
            atime: 10,
            mtime: 22,
            ctime: 99,
        });
        assert(path_ok == Ok(()));
        assert(path_err == Err(()));
        assert(nb == PipeEmptyAction::Eagain);
        assert(blocking == PipeEmptyAction::Wait);
        assert(suppressed);
    }
    true
}

fn main() {}

} // verus!
