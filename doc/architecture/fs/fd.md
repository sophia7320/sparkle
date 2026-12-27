# 文件描述符层与文件系统调用

[架构总览](../README.md) / [文件系统](README.md) / fd 层

## `FileObject` 与 `FdTable`

`kernel/src/fs/fd.rs` 统一表示 fd 槽位指向的对象：

| `FileObject` | 含义 |
| --- | --- |
| `Stdin` / `Stdout` / `Stderr` | 标准流 |
| `File(Arc<FileDescription>)` | 普通文件 |
| `Dir(Arc<FileDescription>)` | 目录 |
| `PipeRead(id)` / `PipeWrite(id)` | 管道端点 |
| `SocketPair { read_id, write_id, flags }` | 双向 socketpair；`flags` 为共享原子状态标志 |
| `Socket(token)` | loopback 网络 socket |

`FdTable` 与槽位：

- `FdTable` 以 `Arc<Mutex<Vec<Option<FdSlot>>>>` 保存槽位；`FdSlot { object, cloexec }`，每槽带 `FD_CLOEXEC`。
- 硬上限 `MAX_FDS = 1024`，实际分配受 `RLIMIT_NOFILE` 约束。
- `dup`/`dup3`/`fork`（未带 `CLONE_FILES`）共享同一 `FileDescription`，因此共享文件偏移与状态标志；`CLONE_FILES` 共享同一张 `FdTable`。
- `close` 只移除 fd 槽位；最后一个引用释放时关闭对象并产生关闭事件。

`FileDescription`：

- 路径键控的打开描述，保存路径、偏移、状态标志、共享数据/元数据与锁。
- `inner` 互斥锁保护描述状态；持有期间可调用 `with_vfs`（`FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER`）或锁 `DetachedFile`（`inner -> DetachedFile`）。
- 方法包括 `metadata`、`lseek`、读写、截断、`mmap_data`、`set_times` 等；锁内闭包不得阻塞或重入。

## 打开描述注册表与脱链快照

- `OPEN_DESCRIPTIONS` 按路径记录弱引用，用于 `unlinkat` 检查 `has_open_path`。
- `unlinkat`：`Vfs::unlink` 删除路径并返回移交的 `(data, FileMeta)`；若存在打开描述，`fd::detach_path` 将所有指向该路径的 `FileDescription` 切换为共享 `DetachedFile` 内存快照（`data`、`FileMeta`、`source_path`，`nlink` 减一）。
- `DetachedFile` 保存文件数据、元数据与来源路径；`ftruncate`/`truncate` 调整长度并补零，`read`/`write`/`pread64`/`pwrite64`/`lseek`/`fstat` 读写或更新快照，`mmap` 使用快照内容建立映射。
- `renameat`/`renameat2` 调用 `fd::rename_path` 更新活描述符及其子路径。
- 该机制是以路径为键的解除链接快照，不是真实 inode 引用：不模拟硬链接/nlink 共享，数据由 VFS 节点按值移交而非复制，新打开无法再按路径访问该文件。
- 锁：`detach_path`/`rename_path` 先释放 `OPEN_DESCRIPTIONS` 锁，再锁 `FileDescription.inner`；描述方法不获取登记表锁。

## 文件系统调用

### `openat` / `open` / `O_TMPFILE`

- 解析 `O_NONBLOCK`/`O_CLOEXEC` 并分别设置文件状态标志与 fd 槽 `FD_CLOEXEC`。
- 打开已有路径时先做一次 `Vfs::metadata` 判定目录/文件/缺失，再按需 `truncate` 或 `create_file`，不分别调用 `exists`/`is_dir`。
- `O_TRUNC`（`0x200`）在打开已有文件时调用 `Vfs::truncate(path, 0)`，失败返回 `ENOENT`。
- `O_TMPFILE | O_DIRECTORY`：
  1. 在 `/tmp` 下创建 `.tmpfile-<pid>-<seq>`。
  2. 立即 `Vfs::unlink` 删除路径并把移交的 `(data, meta)` 交给 `FileDescription::new_file` 与 `fd::detach_path`，形成匿名脱链快照。
  3. `/tmp` 不残留临时文件；关闭后快照随 `FileDescription` 释放。
- `mount`/`umount2` 只校验挂载点目录存在；`statfs`/`fstatfs` 返回固定字段。

### 读写与截断

- `read`/`write`/`pread64`/`pwrite64`：按 `FileObject` 分派；`pread64`/`pwrite64` 不改变文件偏移。
- 管道读先经 `pipe_poll` 判断可读；可读时 `<=256` 字节使用栈缓冲，否则使用 `min(len, 16 KiB)` 堆缓冲；不可读时非阻塞返回 `EAGAIN`，阻塞进入 `wait_pipe_read` 且不分配缓冲区。
- `readv`/`writev`：按 16 字节 `iovec` 数组逐项转发 `read`/`write`，最多 1024 项。
- `lseek`：更新/查询打开描述偏移。
- `truncate`/`ftruncate`：调整文件长度；路径目标调用 VFS，脱链目标调整快照数据与 `FileMeta.size`。
- `fsync`/`fdatasync`：验证 fd 后直接成功，不执行持久化写回。
- `msync`：返回成功。

### 元数据与时间

- `fstat`/`newfstatat`/`statx`：写回 `FileMeta`、权限、大小与时间戳字段；`statx` 支持 `AT_EMPTY_PATH` 等参数。
- `utimensat`：
  - 支持 `times = NULL`（设为当前时间）、`UTIME_NOW`/`UTIME_OMIT`、`AT_EMPTY_PATH` 与空路径。
  - 经 `Vfs::set_times`/`FileDescription::set_times` 更新时间戳并处理 `ENOTDIR`。
  - `set_times` 任一 `Some` 时把 `ctime` 更新为当前时间。
- `faccessat`/`faccessat2`：检查路径存在（`exists`），无权限检查。
- `readlinkat`：对缺失路径返回 `ENOENT`，对现有路径返回 `EINVAL`。

### `fcntl` 与状态标志

`fcntl` 支持：

- `F_GETFD`/`F_SETFD`：`FD_CLOEXEC`。
- `F_DUPFD`/`F_DUPFD_CLOEXEC`：复制 fd 槽位并设置标志。
- `F_GETFL`/`F_SETFL`：文件、socket 与 socketpair 的 `O_NONBLOCK` 等状态标志。
- 打开/创建标志支持 `O_CLOEXEC`/`O_NONBLOCK`；`SOCK_CLOEXEC`/`SOCK_NONBLOCK` 应用于 `socket`/`socketpair`。

### 路径操作

- `mkdirat`、`unlinkat`、`remove_dir`、`renameat`/`renameat2`、`getdents64`、`getcwd`、`chdir`。
- `getdents64` 通过 `with_vfs(list_dir(path))` 获取目录项，拼接 `.`/`..` 并通过 `SharedSpace::with_user_write` 写入用户缓冲；持有任务锁时仅做该用户写入。
- `sys_pipe2`：`with_vfs(create_pipe)` 分配 id，在 `FdTable` 分配 `PipeRead`/`PipeWrite`，按 `O_CLOEXEC` 设置标志。
- `sys_socketpair`：通过 VFS 创建两条反向 pipe，分配两个 `SocketPair`，每个端有独立 `Arc<AtomicUsize>` 共享标志。

## 相关接口

- [kernel/fs/fd.md](../../interface/kernel/fs/fd.md)
- [kernel/fs/api.md](../../interface/kernel/fs/api.md)
- [kernel/fs/vfs.md](../../interface/kernel/fs/vfs.md)
- [管道与 poll](../task/io.md)
- [网络](../network.md)
- [已知限制](../limits.md)
