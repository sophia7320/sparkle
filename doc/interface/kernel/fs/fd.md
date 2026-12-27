# `kernel::fs::fd`

源文件：`fs/fd.rs`。模块定义文件描述符槽表 `FdTable`、共享打开文件描述 `FileDescription`、fd 槽对象 `FileObject`、关闭后唤醒事件 `CloseEvents`，以及供 `fs::api` 使用的 fd 操作分发函数。模块不使用 `unsafe`。

## 常量

```rust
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
```

`MAX_FDS` 为每张 fd 表的硬上限槽数；`POLL*` 为 `poll`/`ppoll` 事件位；`O_NONBLOCK`/`O_CLOEXEC` 为打开/创建标志，`FD_CLOEXEC` 为 `fcntl` 的 fd 标志，`SOCK_*` 与对应 `O_*` 同值。实际分配上限还受当前进程 `RLIMIT_NOFILE` 约束（取 `min(rlimit, MAX_FDS)`）。

## `FileDescription` 与打开文件描述

```rust
pub struct FileDescription {
    inner: Mutex<FileDescInner>,
}
```

私有内部结构：

```rust
struct FileDescInner {
    dir: bool,
    target: FileTarget,
    offset: usize,
    readable: bool,
    writable: bool,
    flags: usize,
}

enum FileTarget {
    Path(String),
    Detached(Arc<Mutex<DetachedFile>>),
}

struct DetachedFile {
    data: Vec<u8>,
    meta: FileMeta,
    source_path: String,
}

static OPEN_DESCRIPTIONS: Mutex<BTreeMap<String, Vec<Weak<FileDescription>>>> = ...; // 私有
```

- `FileDescription` 是共享打开文件描述，不实现 `Clone`；调用方通过 `Arc<FileDescription>` 共享偏移、访问模式、状态标志与路径/脱链目标。
- `inner` 互斥锁保护上述字段；锁持有期间可调用 `with_vfs`（`FileDescription.inner -> VFS -> TASK_MANAGER`）或锁 `DetachedFile`（`FileDescription.inner -> DetachedFile`）；闭包不得阻塞或重入。
- `OPEN_DESCRIPTIONS` 以路径登记 live `FileDescription` 的弱引用，用于 `unlink` 脱链与 `rename` 路径更新；登记表锁与 `FileDescription.inner` 不嵌套持有。

公开方法签名与语义：

```rust
impl FileDescription {
    pub fn new_file(path: String, readable: bool, writable: bool) -> Arc<Self>;
    pub fn new_dir(path: String) -> Arc<Self>;
    pub fn writable(&self) -> bool;
    pub fn flags(&self) -> usize;
    pub fn set_flags(&self, arg: usize);
    pub fn offset(&self) -> usize;
    pub fn advance(&self, count: usize);
    pub fn path(&self) -> Option<String>;
    pub fn source_path(&self) -> String;
    pub fn metadata(&self) -> Result<FileMeta, Errno>;
    pub fn lseek(&self, offset: isize, whence: usize) -> Result<isize, Errno>;
    pub fn read_at(&self, addr: UserAddr, len: usize) -> Result<usize, Errno>;
    pub fn write_at(&self, addr: UserAddr, len: usize) -> Result<usize, Errno>;
    pub fn pread(&self, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno>;
    pub fn pwrite(&self, offset: usize, addr: UserAddr, len: usize) -> Result<usize, Errno>;
    pub fn truncate(&self, len: usize) -> Result<(), Errno>;
    pub fn mmap_data(&self) -> Result<Vec<u8>, Errno>;
    pub fn set_times(&self, atime: Option<TimeSpec>, mtime: Option<TimeSpec>) -> Result<(), Errno>;
}
```

- `new_file(path, readable, writable) -> Arc<Self>`：`dir=false`、`offset=0`、`target=Path(path)`、保存访问模式；初始 `flags`：`(readable,writable)==(true,true)` 为 `2`，`(false,true)` 为 `1`，其他为 `0`。登记弱引用到 `OPEN_DESCRIPTIONS`。
- `new_dir(path) -> Arc<Self>`：`dir=true`、`offset=0`、`readable=false`、`writable=false`、`flags=0`、`target=Path(path)`；登记弱引用。
- `writable()` 返回访问模式布尔值；`flags()` 读取状态标志；`set_flags(arg)` 保留 `inner.flags & 0x3` 低两位并写入 `arg & !0x3`（不清除访问位字节）。
- `offset()` 返回当前偏移；`advance(count)` 使用 `saturating_add` 增加偏移。
- `path()`：`Path(p)` 返回 `Some(p.clone())`；`Detached` 返回 `None`。
- `source_path()`：`Path(p)` 返回路径；`Detached` 返回 `detached.source_path`；脱链后仍保留用于设备号/设备 ioctl 识别。
- `metadata()`：`Path(p)` 调 `with_vfs(|vfs| vfs.metadata(p)).flatten().ok_or(ENOENT)`；`Detached` 返回锁内 `meta` 的拷贝。
- `lseek(offset, whence)`：目录直接返回当前 `offset as isize`（忽略参数且不改偏移）；文件当前偏移 `current`，大小 `size` 为路径 VFS `metadata.size`（缺失按 0）或 detached `data.len()`；`whence` `0=SEEK_SET` 使用 `offset`、`1=SEEK_CUR` 使用 `current.checked_add(offset)`、`2=SEEK_END` 使用 `size.checked_add(offset)`，其他或 `next < 0` 返回 `EINVAL`；成功写入新偏移并返回 `Ok(next)`；溢出 `EINVAL`。
- `read_at(addr, len)`：要求 `readable` 否则 `EBADF`；读取当前偏移处至多 `len` 字节（文件路径按 1024 字节块循环 `Vfs::read_at`，路径缺失 `ENOENT`；detached 从内存数据读取，越过末尾返回 0；用户拷贝失败 `EFAULT`，偏移溢出 `ERANGE` 或 `EFAULT`）；成功后 `inner.offset = old.offset.checked_add(total).ok_or(ERANGE)?`，返回读取字节数。
- `write_at(addr, len)`：要求 `writable` 否则 `EBADF`；文件路径按 512 字节块先 `copy_from_user` 再 `Vfs::write_at`（路径缺失 `ENOENT`）；detached 按 512 字节块扩展 `data`（超出部分补零）并复制，随后更新 `detached.meta.size = data.len()`；成功后累加当前偏移（溢出 `ERANGE`），返回写入字节数。
- `pread(offset, addr, len)`：要求 `readable` 否则 `EBADF`；在显式 `offset` 读取，不修改当前偏移；路径/detached 语义同 `read_at` 的读取部分。
- `pwrite(offset, addr, len)`：要求 `writable` 否则 `EBADF`；在显式 `offset` 写入，不修改当前偏移；detached 更新 `meta.size`。
- `truncate(len)`：路径目标调用 `with_vfs(|vfs| vfs.truncate(path,len))`；未安装/路径不存在返回 `ENOENT`，VFS 返回 `false` 返回 `EINVAL`，`true` 返回 `Ok(())`；detached 目标 `data.resize(len, 0)` 并写入 `meta.size = len as u64`，返回 `Ok(())`；不检查 `writable`（由调用方检查）。
- `mmap_data()`：路径目标调用 `with_vfs(|vfs| vfs.read_file(path)).flatten().ok_or(ENOENT)`；detached 返回 `data.clone()`；不修改偏移。
- `set_times(atime, mtime)`：`None` 保持对应时间戳不变。路径目标调用 `with_vfs(|vfs| vfs.set_times(path, atime, mtime) || vfs.exists(path))`：VFS 未安装返回 `ENOENT`；`set_times` 成功或路径仍存在视为成功（`ProcFs`/`DevFs` 的 `set_times` 返回 `false` 且路径存在时仍成功），否则 `ENOENT`。detached 目标更新 `meta.atime`/`meta.mtime` 中提供的值，并在至少一个 `Some` 时把 `meta.ctime` 置为 `TimeSpec::now()`。

## 路径登记、脱链与重命名

```rust
pub fn has_open_path(path: &str) -> bool;
pub fn detach_path(path: &str, data: Vec<u8>, meta: FileMeta);
pub fn rename_path(old: &str, new: &str);
```

- `has_open_path(path)`：锁 `OPEN_DESCRIPTIONS`，对 `path` 的列表执行 `retain(|weak| weak.strong_count() > 0)`；列表为空时删除键并返回 `false`，否则返回 `true`；不返回描述句柄。
- `detach_path(path, data, meta)`：从 `OPEN_DESCRIPTIONS` 移除 `path` 并取出仍可 upgrade 的 `Arc<FileDescription>`；无 live 描述则直接返回（`data` 随之释放）；创建共享 `DetachedFile { data, meta: FileMeta { nlink: meta.nlink.saturating_sub(1), ..meta }, source_path: path.to_string() }` 放入 `Arc<Mutex<_>>`；`data` 由调用方移交所有权，不复制；对每个 live 描述锁 `inner`，若目标仍是 `Path(current)` 且 `current == path` 则替换为 `Detached(shared)`；被同一路径登记的其他描述共享同一 `DetachedFile`。
- `rename_path(old, new)`：锁 `OPEN_DESCRIPTIONS`，取出键 `old` 以及前缀 `format!("{old}/")` 下的所有登记条目，按后缀改键为 `new` 或 `new/rest`；释放登记表锁后，对取出的每个 live 描述锁 `inner`：`Path(current == old)` 改为 `new`；`Path(current)` 以 `old/` 为前缀时替换该前缀为 `new/`；最后重新登记新键的弱引用。无 live 描述时不操作描述。

## `FileObject`

```rust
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
```

- `File`/`Dir` 持有共享打开文件描述 `Arc<FileDescription>`；克隆 `FileObject` 共享描述（偏移/标志/脱链目标）。
- `PipeRead`/`PipeWrite` 保存 VFS 管道 id；`SocketPair { read_id, write_id, flags }` 保存两个方向管道 id（`read_id` 为本端读取队列、`write_id` 为本端写入队列）与两端共享的状态标志 `Arc<AtomicUsize>`（初始为访问模式 `2`，可叠加 `O_NONBLOCK`）；`Socket(token)` 保存 loopback 网络 socket token（`net::is_token` 范围的 token 属于 net，非 net 范围由调用方按普通 socketpair 之外的种类处理）。
- 私有方法：
  - `matches_pipe_writer(&self, id)`：匹配 `PipeWrite(id)`、`SocketPair { write_id == id }`、`Socket(token == id)`。
  - `matches_pipe_reader(&self, id)`：匹配 `PipeRead(id)`、`SocketPair { read_id == id }`；不匹配 `Socket(token)`。
  - `record_close(&self, events: &mut CloseEvents)`：`PipeRead(id)` 追加 `wake_writers`；`PipeWrite(id)` 追加 `wake_readers`；`SocketPair { read_id, write_id, .. }` 追加 `wake_writers(read_id)` 与 `wake_readers(write_id)`；`Socket(token)` 追加 `net_tokens`；其余不记录。

## `CloseEvents`

```rust
#[derive(Default)]
pub struct CloseEvents {
    pub wake_readers: Vec<usize>,
    pub wake_writers: Vec<usize>,
    pub net_tokens: Vec<usize>,
}

impl CloseEvents {
    pub fn record(&mut self, object: &FileObject);
    pub fn append(&mut self, other: Self);
    pub fn wake(&mut self);
}
```

- 在持有 `TASK_MANAGER` 时只记录事件（`record`/`append` 不获取 VFS/NET）；`wake(&mut self)` 必须在释放任务表锁后调用。
- `record(object)` 委托 `FileObject::record_close`；`append(other)` 把 `other` 的三个 `Vec` 移动到自身对应字段。
- `wake()`：依次 drain `wake_readers` 调用 `wake_pipe_readers(id)`，drain `wake_writers` 调用 `wake_pipe_writers(id)`；若 `net_tokens` 非空，对每个 token：仅当 `!process::has_pipe_writer(token)` 时在 `net::with_net` 中 `state.sockets.remove(&token)`；随后调用一次 `net::wake_net()`。内部调用 `wake_pipe_*`/`wake_net` 会唤醒 `WaitingPoll`/网络等待者；调用时不得持有 `TASK_MANAGER`/`VFS`/`NET`。

## `FdTable`

```rust
#[derive(Clone)]
struct FdSlot {
    object: FileObject,
    cloexec: bool,
}

#[derive(Clone)]
pub struct FdTable {
    slots: Arc<Mutex<Vec<Option<FdSlot>>>>,
}

impl FdTable {
    pub fn new() -> Self;
    pub fn stdio() -> Self;
    pub fn fork_clone(&self) -> Self;
    pub fn share(&self) -> Self;
    pub fn same(&self, other: &Self) -> bool;
    pub fn alloc(&self, object: FileObject) -> Result<usize, Errno>;
    pub fn alloc_with_limit(&self, object: FileObject, limit: usize) -> Result<usize, Errno>;
    pub fn alloc_from(&self, min: usize, object: FileObject) -> Result<usize, Errno>;
    pub fn set_cloexec(&self, fd: usize, cloexec: bool) -> Result<(), Errno>;
    pub fn cloexec(&self, fd: usize) -> Result<bool, Errno>;
    pub fn get(&self, fd: usize) -> Option<FileObject>;
    pub fn set(&self, fd: usize, object: FileObject) -> Result<Option<FileObject>, Errno>;
    pub fn close(&self, fd: usize) -> Option<FileObject>;
    pub fn drain(&self) -> Vec<FileObject>;
    pub fn take_cloexec(&self) -> Vec<FileObject>;
    pub fn has_writer(&self, id: usize) -> bool;
    pub fn has_reader(&self, id: usize) -> bool;
}
```

- `FdSlot` 保存槽对象与每槽 `cloexec`（`FD_CLOEXEC`）标志；`slots` 是 `Arc<Mutex<Vec<Option<FdSlot>>>>`。`derive(Clone)` 克隆 `Arc`，因此 `.clone()` 共享同一张表；`share()` 也克隆 `Arc`；`fork_clone()` 克隆槽向量并放入新 `Arc`，槽中的 `FdSlot`（含 `cloexec` 标志）一并复制，`FileObject` 克隆共享文件描述/管道/网络 token；`same(other)` 使用 `Arc::ptr_eq` 判断是否同一共享表（`CLONE_FILES`）。
- `new()` 空表；`stdio()` 槽 0/1/2 为 `Stdin`/`Stdout`/`Stderr`，`cloexec=false`。`Process::new` 使用 `FdTable::stdio()`。
- 私有 `alloc_slot(min, object, cloexec, limit)`：`limit = min(limit, MAX_FDS)`；`min >= limit` 返回 `EMFILE`；在 `[min, min(slots.len(), limit))` 查找首个 `None` 槽并写入 `FdSlot::new(object, cloexec)`；否则 `index = max(min, slots.len())`，若 `index >= limit` 返回 `EMFILE`；`try_reserve(index + 1 - slots.len())` 失败返回 `ENOMEM`；`resize(index + 1, None)` 后写入槽并返回索引。
- `alloc(object)` 等价 `alloc_slot(0, object, false, MAX_FDS)`；`alloc_with_limit(object, limit)` 使用调用方上限与 `cloexec=false`；`alloc_from(min, object)` 等价 `alloc_slot(min, object, false, MAX_FDS)`。
- `set_cloexec(fd, cloexec)` / `cloexec(fd)`：读写指定有槽 fd 的 `FD_CLOEXEC` 标志；fd 越界或槽空返回 `EBADF`。
- `get(fd)` 克隆槽对象，越界或空返回 `None`。
- 私有 `set_slot(fd, object, cloexec)`：`fd >= MAX_FDS` 返回 `EBADF`；必要时 `try_reserve`（失败 `ENOMEM`）并扩展 `resize(fd + 1, None)`；用 `Some(FdSlot::new(object, cloexec))` 替换槽并返回被替换的旧 `Option<FileObject>`。
- `set(fd, object)` 等价 `set_slot(fd, object, false)`（`FD_CLOEXEC` 清除）。
- `close(fd)`：取走并返回槽对象，越界/空返回 `None`（槽置 `None`，不扩展槽表）。
- `drain()`：锁槽表 drain 全部槽并展平返回所有 `FileObject`；表清空但保留容量。
- `take_cloexec()`：遍历槽表，对 `cloexec` 为真的槽执行 `take()` 并收集其 `FileObject`（槽置 `None`）；供 `execve` 关闭带 `FD_CLOEXEC` 的描述符，调用方在锁外记录 `CloseEvents` 并 `wake()`。
- `has_writer(id)`：扫描全部槽，调用 `FileObject::matches_pipe_writer(id)`；`has_reader(id)` 扫描并调用 `matches_pipe_reader(id)`（`Socket(token)` 只匹配 writer，不匹配 reader）。

## fd 分发函数

```rust
pub fn current_object(fd: usize) -> Result<FileObject, Errno>;
pub fn alloc_current(object: FileObject) -> Result<usize, Errno>;
pub fn set_cloexec_current(fd: usize, cloexec: bool) -> Result<(), Errno>;
pub fn cloexec_current(fd: usize) -> Result<bool, Errno>;
pub fn set_times_current(
    fd: usize,
    atime: Option<TimeSpec>,
    mtime: Option<TimeSpec>,
) -> SyscallResult;
pub fn close_current(fd: usize) -> SyscallResult;
pub fn dup_current(old: usize) -> Result<usize, Errno>;
pub fn dup3_current(old: usize, new: usize) -> Result<usize, Errno>;
pub fn fcntl_current(fd: usize, cmd: usize, arg: usize) -> SyscallResult;
```

- 私有 `nofile_limit_of(proc)` 读取 `proc.rlimits[RLIMIT_NOFILE].0` 并在超过 `MAX_FDS` 时钳制到 `MAX_FDS`；`pub(crate) alloc_in(proc, object, cloexec)` 以该上限调用 `alloc_slot(0, object, cloexec, limit)`，供 `pipe2`/`socketpair` 等直接为当前进程分配 fd 的路径使用。
- `current_object(fd)`：`with_current_process(|proc| proc.fds.get(fd)).flatten().ok_or(EBADF)`；无当前进程、fd 越界或空槽均 `EBADF`。
- `alloc_current(object)`：在当前进程上以 `RLIMIT_NOFILE` 与 `MAX_FDS` 的较小值调用 `alloc_with_limit`；无当前进程 `EBADF`，达到上限/分配失败透传 `EMFILE`/`ENOMEM`。
- `set_cloexec_current(fd, cloexec)` / `cloexec_current(fd)`：经当前进程 `FdTable` 读写 `FD_CLOEXEC`；无当前进程 `EBADF`。
- `set_times_current(fd, atime, mtime)`：取 `current_object(fd)?`；`File(desc)`/`Dir(desc)` 调用 `desc.set_times(atime, mtime)?`，其他对象无操作；返回 `Ok(0)`。
- `close_current(fd)`：在当前进程槽表 `close(fd)`，无当前进程/空槽 `EBADF`；释放任务锁后构造 `CloseEvents` 并以旧对象 `record`、调用 `wake()`；返回 `Ok(0)`。
- `dup_current(old)`：取旧对象后在当前进程按 `RLIMIT_NOFILE` 限制调用 `alloc_with_limit` 到最小空槽，返回新 fd；`old` 无效 `EBADF`，达到限制 `EMFILE`/`ENOMEM`；新旧 slot 的 `FileObject` 共享 `FileDescription`/管道 id（或标准 fd 变体复制）。
- `dup3_current(old, new)`：先取旧对象（无效 `EBADF`）；`old == new` 直接返回 `Ok(new)`（不覆盖）；否则 `set(new, object)`（`new >= MAX_FDS` → `EBADF`，扩展分配失败 `ENOMEM`）；若替换了旧对象则释放任务锁后用 `CloseEvents` 记录并 `wake()`；返回 `Ok(new)`。`dup3` 系统调用层在 `flags & O_CLOEXEC != 0` 时再对返回的 fd 设置 `FD_CLOEXEC`。
- `fcntl_current(fd, cmd, arg)`：取 `current_object(fd)?`：
  - `cmd 0`（`F_DUPFD`）与 `1030`（`F_DUPFD_CLOEXEC`）：在当前进程按 `RLIMIT_NOFILE` 限制调用 `alloc_slot(arg, object, cmd == 1030, limit)`，返回新 fd（`arg` 达到/超过限制 `EMFILE`）。
  - `cmd 1`（`F_GETFD`）：返回 `FD_CLOEXEC`（1）或 `0`；`cmd 2`（`F_SETFD`）：按 `arg & FD_CLOEXEC != 0` 写 `FD_CLOEXEC`，返回 `0`。
  - `cmd 3`（`F_GETFL`）：`File(desc)` 返回 `desc.flags() as isize`，`Socket(token)` 返回 `net::api::socket_fcntl_flags(token)`，`SocketPair { flags, .. }` 返回 `flags.load(Ordering::Relaxed) as isize`，其他 `0`。
  - `cmd 4`（`F_SETFL`）：`File(desc)` 调用 `desc.set_flags(arg)`；`Socket(token)` 保留低两位访问模式并写入 `access | (arg & !0x3)`；`SocketPair { flags, .. }` 保持低两位访问模式并原子写 `access | (arg & !0x3)`；其他无操作；返回 `0`。
  - 其他 `cmd` 返回 `0`。`fd` 无效时 `EBADF`。

### 元数据、偏移、截断、读写

```rust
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

pub fn stat_current(fd: usize) -> Result<FdStat, Errno>;
pub fn lseek_current(fd: usize, offset: isize, whence: usize) -> SyscallResult;
pub fn pread_current(fd: usize, offset: usize, addr: UserAddr, len: usize) -> SyscallResult;
pub fn pwrite_current(fd: usize, offset: usize, addr: UserAddr, len: usize) -> SyscallResult;
pub fn ftruncate_current(fd: usize, len: usize) -> SyscallResult;
pub fn read_current(fd: usize, addr: UserAddr, len: usize) -> SyscallResult;
pub fn write_current(fd: usize, addr: UserAddr, len: usize) -> SyscallResult;
```

- `stat_current(fd)`：`Stdin`/`Stdout`/`Stderr` 返回 `mode=0o020666,nlink=1,size=0,inode=0,source_path=None`；`PipeRead`/`PipeWrite` 返回 `mode=0o010600,nlink=1,size=0,inode=0,source_path=None`；`Socket`/`SocketPair` 返回 `mode=0o140777,nlink=1,size=0,inode=0,source_path=None`；以上三类时间戳均为 `TimeSpec::default()`；`Dir`/`File` 调 `desc.metadata()?`（路径不存在 `ENOENT`）并返回 `FdStat { mode, nlink, size, inode, source_path: Some(desc.source_path()), atime, mtime, ctime }`。`fd` 无效/无当前进程 `EBADF`。
- `lseek_current(fd,offset,whence)`：`File(desc)` 调用 `desc.lseek(offset,whence)`；`Dir(desc)` 返回 `Ok(desc.offset() as isize)`（忽略请求参数不改偏移）；其他 `EINVAL`；无 fd `EBADF`。
- `pread_current`:仅 `File(desc)` 调用 `desc.pread(offset,addr,len)`；其他 `EBADF`；`pwrite_current` 同理仅 `File(desc)` 调用 `desc.pwrite`，其他 `EBADF`。
- `ftruncate_current(fd,len)`：仅 `File(desc)`；非 File 返回 `EINVAL`；`!desc.writable()` 返回 `EBADF`；`desc.truncate(len)?` 后返回 `Ok(0)`；路径/脱链错误透传（路径缺失 `ENOENT`，VFS 失败 `EINVAL`，脱链 resize 成功）。
- `read_current(fd,addr,len)`：`Stdin` 返回 `Ok(0)`；`Stdout`/`Stderr`/`Dir`/`PipeWrite` 返回 `EBADF`；`File(desc)` 调 `desc.read_at(addr,len)`；`PipeRead(id)` 调 `read_pipe(id, addr, len, false)`；`SocketPair{read_id,flags,..}` 以 `flags & O_NONBLOCK != 0` 调 `read_pipe(read_id, ...)`；`Socket(token)` 调 `net::api::socket_read(token, addr.as_usize(), len)`。
- `write_current(fd,addr,len)`：`Stdout`/`Stderr` 调 `write_console(addr,len)`（256 字节块 `copy_from_user` 后 `ostd::hal::console_write_bytes`，不区分流），完成后调用 `process::suppress_resched()` 抑制本次系统调用返回时的调度切换；`File(desc)` 调 `desc.write_at(addr,len)`；`PipeWrite(id)` 调 `write_pipe(id, addr, len, false)`；`SocketPair{write_id,flags,..}` 以 `flags & O_NONBLOCK != 0` 调 `write_pipe(write_id, ...)`；`Socket(token)` 调 `net::api::socket_write(token, addr.as_usize(), len)`；`Stdin`/`Dir`/`PipeRead` 返回 `EBADF`。
- 私有 `read_pipe(id, addr, len, nonblock)`：`len == 0` 返回 `Ok(0)`；先 `pipe_poll(id)`（不存在 `EBADF`），不可读时 `nonblock` 返回 `EAGAIN`，否则调用 `wait_pipe_read(id,addr,len)` 并返回 `Ok(0)`（无写端不改状态）；可读时取 `want = min(len,PIPE_CAPACITY=16 KiB)`，`want <= 256` 使用栈缓冲，否则使用 `vec![0u8; want]`，`with_vfs(|vfs| vfs.pipe_read(id,&mut buf))` 后拷贝到用户（`EFAULT` 且管道数据已消费），调用 `wake_pipe_writers(id)`，返回字节数。
- 私有 `write_pipe(id, addr, len, nonblock)`：4096 字节块 `copy_from_user` 后 `with_vfs(|vfs| vfs.pipe_write(id,&chunk))`（失败 `EBADF`）；`count==0` 且尚未写入时：`nonblock` 返回 `EAGAIN`，否则若 `wait_pipe_write(id)` 成功则返回 `Ok(0)`（进程进入 `WaitingPipe`，保存 `ctx` 回退 4 字节），否则 `EPIPE`；若已有部分写入则停止；有写入时调用 `wake_pipe_readers(id)` 与 `process::request_resched()`，返回总字节数。

### poll 与 select 就绪判定

```rust
pub fn poll_revents(object: &FileObject, events: u16) -> u16;
pub fn select_ready(object: &FileObject, want_read: bool, want_write: bool) -> (bool, bool);
```

- `poll_revents(object, events)`：
  - `PipeRead(id)`：`with_vfs` `pipe_poll(id)` 为 `None` → `POLLNVAL`；请求 `POLLIN` 且 `poll.readable` 置 `POLLIN`；`!process::has_pipe_writer(id)` 置 `POLLHUP`。
  - `PipeWrite(id)`：`pipe_poll` 为 `None` → `POLLNVAL`；`!process::has_pipe_reader(id)` → `POLLERR`；否则请求 `POLLOUT` 且 `poll.writable` 置 `POLLOUT`，否则 `0`。
  - `SocketPair { read_id, write_id, .. }`：`pipe_poll(read_id)` 为 `None` → `POLLNVAL`；请求 `POLLIN` 且 `readable` 置 `POLLIN`；`!has_pipe_writer(read_id)` 置 `POLLHUP`；`!has_pipe_reader(write_id)` 置 `POLLERR`；否则请求 `POLLOUT` 且 `pipe_poll(write_id).writable` 置 `POLLOUT`。
  - `Socket(token)`：调用 `net::api::socket_select_ready(token, events & POLLIN != 0, events & POLLOUT != 0)`，将返回的读/写就绪分别映射为 `POLLIN`/`POLLOUT`（不在此函数计算 HUP/ERR/NVAL）。
  - 其他（`Stdin`/`Stdout`/`Stderr`/`File`/`Dir`）：返回 `events & (POLLIN | POLLOUT)`。
- `select_ready(object, want_read, want_write)`：
  - `PipeRead(id)`：`(want_read && pipe_select_readable(id), false)`，其中 `pipe_select_readable = pipe_poll(id).readable || !has_pipe_writer(id)`。
  - `PipeWrite(id)`：`(false, want_write && pipe_select_writable(id))`，其中 `pipe_select_writable = !has_pipe_reader(id) || pipe_poll(id).writable`。
  - `SocketPair { read_id, write_id, .. }`：分别对 `read_id` 与 `write_id` 计算上述读/写就绪。
  - `Socket(token)`：调用 `net::api::socket_select_ready(token, want_read, want_write)`。
  - 其他：`(want_read, want_write)`（请求即就绪）。

## 锁、所有权与零成本说明

- 锁顺序：`FileDescription.inner` 可在持有期间调用 `with_vfs`，形成 `FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER`（仅 `ProcFs` 路径进入任务表锁）；`FileDescription.inner -> DetachedFile`；`TASK_MANAGER -> FdTable.slots`（进程侧 fd 访问经 `with_current_process`）；`CloseEvents::wake` 在释放任务锁后依次调用 `wake_pipe_*`、按需 `net::with_net` 与 `net::wake_net`。`OPEN_DESCRIPTIONS` 锁与描述内锁不嵌套持有：`detach_path`/`rename_path` 先释放登记表锁再锁 `desc.inner`，描述方法不获取登记表锁；`FdTable.slots` 方法不调用描述/组件锁（除 `FileObject` 克隆不锁描述）。
- `FileDescription` 所有权由 `Arc` 共享，`File`/`Dir` 槽克隆共享同一描述；`FdTable::fork_clone` 复制槽位（含 `cloexec`）但共享描述/端点 id；`CLONE_FILES` 通过 `share` 共享同一 `Arc<Mutex<Vec<Option<FdSlot>>>>` 槽表。`drain`/`close`/`take_cloexec` 只移除槽所有权，描述在其他共享引用存在时仍存活；脱链通过 `DetachedFile` 的共享 `Arc<Mutex<_>>` 保留未链接数据；`SocketPair` 两端共享 `Arc<AtomicUsize>` 状态标志。
- 无 `unsafe`；fd 分发不经过动态 trait 对象或运行时表扫描。`FdTable` 以 `Vec<Option<FdSlot>>` 首次适配分配 fd 并受 `RLIMIT_NOFILE` 限制；`FileObject` 克隆为 `Arc` 引用计数增加；路径/脱链读写使用固定栈块（1024/512/256 字节）分块拷贝，不复制完整文件；`poll`/`select` 判定按需查询 VFS/net，不保存额外就绪快照。
