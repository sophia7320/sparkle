# `kernel::fs::vfs`

源文件：`fs/vfs.rs`。

## 类型

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeSpec {
    pub sec: i64,
    pub nsec: i64,
}

impl TimeSpec {
    pub fn now() -> Self; // 由 hal::current_time_us() 换算秒与纳秒
}

#[derive(Clone, Copy)]
pub struct FileMeta {
    pub inode: u64,
    pub size: u64,
    pub mode: u32,
    pub nlink: u32,
    pub atime: TimeSpec,
    pub mtime: TimeSpec,
    pub ctime: TimeSpec,
}

#[derive(Clone, Copy)]
pub struct PipePoll {
    pub readable: bool, // 管道至少缓存 1 字节
    pub writable: bool, // 管道至少剩余 1 字节容量
}
```

`TimeSpec` 表示访问/修改/状态变更时间；`TimeSpec::now()` 将 `current_time_us()` 拆分为 `sec = us / 1_000_000` 与 `nsec = (us % 1_000_000) * 1_000`。`FileMeta` 是文件元数据快照；`mode` 为 POSIX 类型位 + 权限位的原始 `u32`（各实现使用 `0o040xxx` 目录、`0o100xxx` 文件、`0o120xxx` 符号链接、`0o020xxx` 设备、`0o010xxx` 管道、`0o140xxx` socket 等）；`atime`/`mtime`/`ctime` 为时间戳，`MemVfs` 维护实时值，`Ext4Overlay` 基础元数据、`ProcFs` 与 `DevFs` 使用零值。`PipePoll` 是不消费数据的管道就绪快照。

## `Vfs` trait

```rust
pub trait Vfs: Send {
    fn exists(&self, path: &str) -> bool;
    fn is_dir(&self, path: &str) -> bool;
    fn metadata(&self, path: &str) -> Option<FileMeta>;
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    fn create_file(&mut self, path: &str) -> bool;
    fn mkdir(&mut self, path: &str) -> bool;
    fn unlink(&mut self, path: &str) -> Option<(Vec<u8>, FileMeta)>;
    fn rename(&mut self, _old: &str, _new: &str) -> bool { false }
    fn remove_dir(&mut self, _path: &str) -> bool { false }
    fn write_at(&mut self, path: &str, offset: usize, data: &[u8]) -> Option<usize>;
    fn truncate(&mut self, _path: &str, _len: usize) -> bool { false }
    fn set_times(
        &mut self,
        _path: &str,
        _atime: Option<TimeSpec>,
        _mtime: Option<TimeSpec>,
    ) -> bool { false }
    fn read_at(&self, path: &str, offset: usize, out: &mut [u8]) -> Option<usize>;
    fn list_dir(&self, path: &str) -> Option<Vec<(String, bool)>>;
    fn create_pipe(&mut self) -> usize;
    fn pipe_write(&mut self, id: usize, data: &[u8]) -> Option<usize>;
    fn pipe_read(&mut self, id: usize, out: &mut [u8]) -> Option<usize>;
    fn pipe_poll(&self, id: usize) -> Option<PipePoll>;
}
```

方法契约（所有实现共同遵守的语义）：

- 查询/读取方法（`exists`/`is_dir`/`metadata`/`read_file`/`read_at`/`list_dir`/`pipe_poll`）要求 `&self`；变更方法要求 `&mut self`。
- `unlink(path)` 删除非目录节点并返回移交所有权的 `(data, FileMeta)` 快照（路径不存在、为目录或删除失败返回 `None`），供 `fs::api` 直接交给 `fd::detach_path` 创建脱链快照，避免复制文件内容。
- `fs::fd` 的 `FileDescription` 通过 `metadata`、`read_at`、`write_at`、`truncate`、`set_times`、`read_file` 等路径接口访问文件/目录；`fs::api` 使用 `exists`/`is_dir`/`list_dir` 等接口，并在 `unlink`/`remove_dir`/`rename` 成功后调用 `fd::detach_path`/`fd::rename_path` 同步 live 打开描述。
- `read_file` 返回完整内容拷贝；`read_at` 返回实际读取字节数，目录或越过末尾通常返回 `Some(0)`，路径不存在返回 `None`。
- `write_at` 返回实际写入字节数，路径不存在/为目录返回 `None`；`truncate` 默认返回 `false`，成功返回 `true`；`set_times(path, atime, mtime)` 中 `None` 表示保持对应时间戳不变，任一 `Some` 时成功实现同时把 `ctime` 更新为当前时间，默认返回 `false`，成功返回 `true`；`rename`/`remove_dir` 默认返回 `false`，表示不支持或失败。`RootFs` 将 `set_times` 路由到 `/dev/shm` 对应的 `MemVfs` 或根 overlay，`ProcFs`/`DevFs` 返回 `false`。
- `list_dir` 返回 `(名称, 是否目录)` 列表，非目录/不存在返回 `None`。
- 管道：`create_pipe` 返回管道 id；`pipe_write`/`pipe_read` 返回实际字节数，id 不存在返回 `None`；`pipe_poll` 返回 `None` 表示管道不存在；缓冲区容量由实现决定（当前 `MemVfs` 为 16 KiB）。`fs::fd` 的 `poll_revents`/`select_ready` 使用 `pipe_poll` 计算管道与 socketpair 的就绪位；`fs::api` 的 `ppoll`/`pselect6` 经 `fs::fd` 使用；`process::wake_pipe_*` 在管道事件/关闭时唤醒 `WaitingPoll` 任务与网络等待者。
- trait 要求 `Send`，因为全局 `Box<dyn Vfs>` 在互斥锁下被跨调用共享；`with_vfs` 提供 `&mut dyn Vfs` 访问。

## 全局挂载

```rust
static VFS: spin::Lazy<Mutex<Option<Box<dyn Vfs>>>> = ...; // 私有

pub fn normalize(cwd: &str, path: &str) -> String;
pub fn install(vfs: Box<dyn Vfs>);
pub fn with_vfs<R>(f: impl FnOnce(&mut dyn Vfs) -> R) -> Option<R>;
```

- `normalize(cwd, path) -> String`：纯路径词法规范化：`path` 不以 `/` 开头时以 `cwd` 按 `/` 切分为初始分量；逐段忽略空段和 `.`，`..` 弹出末尾分量；结果以 `/` 开头且不含重复 `/` 或尾 `/`（根为 `"/"`）。不解析符号链接、不访问 VFS、`..` 越过根时停留在根（空分量出栈为空）。
- `install(vfs)`：加锁将全局 `Option<Box<dyn Vfs>>` 替换为 `Some(vfs)`；覆盖旧实现并释放旧对象。当前仅 `fs::init` 经 `RootFs::install_from_ext4` 调用一次。
- `with_vfs(f)`：锁定全局 VFS；未安装返回 `None`；已安装则对 `&mut dyn Vfs` 执行闭包并返回 `Some(R)`。锁在闭包执行期间持有，闭包内禁止阻塞或重入 `with_vfs`（自旋锁不可重入）；当前 `ProcFs` 方法在该锁内读取任务表（`VFS -> TASK_MANAGER` 顺序，见顶层 README）；`FileDescription` 方法在持有描述内锁时调用 `with_vfs`（`FileDescription.inner -> VFS -> TASK_MANAGER`）。
