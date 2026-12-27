# `kernel::fs::api`

源文件：`fs/api.rs`。模块通过 `#[syscall_api] mod handlers { ... }` 生成 `pub enum Syscall`（38 个变体）与 `pub fn dispatch(num: u16, args: &crate::syscall::SyscallArgs) -> Option<crate::syscall::SyscallResult>`，并用 `pub use handlers::*;` 导出全部 `pub fn sys_*` 处理函数（签名均为 `pub fn sys_*(args: &SyscallArgs) -> SyscallResult`）。具体实现位于私有模块 `sys_impl`，仅通过 glob 导入在模块内调用；下表中的实现名（`*_impl`）不是公开 API。

## 处理函数清单

| 编号 | 变体 / 处理函数 | 内部实现 |
| --- | --- | --- |
| 17 | `GetCwd` / `sys_getcwd` | `getcwd_impl` |
| 23 | `Dup` / `sys_dup` | `dup_impl` |
| 24 | `Dup3` / `sys_dup3` | `dup3_impl` |
| 25 | `Fcntl` / `sys_fcntl` | `fcntl_impl` |
| 29 | `Ioctl` / `sys_ioctl` | `ioctl_impl` |
| 34 | `MkdirAt` / `sys_mkdirat` | `mkdirat_impl` |
| 35 | `UnlinkAt` / `sys_unlinkat` | `unlinkat_impl` |
| 38 | `RenameAt` / `sys_renameat` | `renameat_impl` |
| 39 | `Umount2` / `sys_umount2` | `umount2_impl` |
| 40 | `Mount` / `sys_mount` | `mount_impl` |
| 43 | `Statfs` / `sys_statfs` | `statfs_impl` |
| 44 | `Fstatfs` / `sys_fstatfs` | `fstatfs_impl` |
| 45 | `Truncate` / `sys_truncate` | `truncate_impl` |
| 46 | `Ftruncate` / `sys_ftruncate` | `ftruncate_impl` |
| 48 | `FaccessAt` / `sys_faccessat` | `faccessat_impl` |
| 49 | `Chdir` / `sys_chdir` | `chdir_impl` |
| 56 | `OpenAt` / `sys_openat` | `openat_impl` |
| 57 | `Close` / `sys_close` | `close_impl` |
| 59 | `Pipe2` / `sys_pipe2` | `pipe2_impl` |
| 61 | `GetDents64` / `sys_getdents64` | `getdents64_impl` |
| 62 | `Lseek` / `sys_lseek` | `lseek_impl` |
| 63 | `Read` / `sys_read` | `read_impl` |
| 64 | `Write` / `sys_write` | `write_impl` |
| 66 | `Writev` / `sys_writev` | `handlers::sys_writev`（内联） |
| 67 | `Pread64` / `sys_pread64` | `pread64_impl` |
| 68 | `Pwrite64` / `sys_pwrite64` | `pwrite64_impl` |
| 73 | `Ppoll` / `sys_ppoll` | `ppoll_impl` |
| 78 | `Readlinkat` / `sys_readlinkat` | 恒 `Err(Errno::EINVAL)` |
| 79 | `NewFstatat` / `sys_newfstatat` | `newfstatat_impl` |
| 80 | `Fstat` / `sys_fstat` | `fstat_impl` |
| 82 | `Fsync` / `sys_fsync` | `fsync_impl` |
| 83 | `Fdatasync` / `sys_fdatasync` | `fsync_impl` |
| 88 | `UtimensAt` / `sys_utimensat` | `utimensat_impl` |
| 199 | `SocketPair` / `sys_socketpair` | `socketpair_impl` |
| 276 | `RenameAt2` / `sys_renameat2` | `renameat2_impl` |
| 291 | `Statx` / `sys_statx` | `statx_impl` |
| 439 | `FaccessAt2` / `sys_faccessat2` | `faccessat_impl` |
| 227 | `Msync` / `sys_msync` | `handlers::sys_msync`（内联，恒 `Ok(0)`） |

## 内部解析与文件描述符操作

- 常量：`AT_FDCWD: isize = -100`；私有 `static TMPFILE_SEQ: AtomicUsize = AtomicUsize::new(1)`。
- 私有 `OpenFlags: usize` bitflags（`from_bits_retain`）：`WRONLY=0x1`、`ACCMODE=0x3`、`CREATE=0x40`、`TRUNC=0x200`、`DIRECTORY=0x10000`、`TMPFILE=0x400000`，其余位保留但忽略。
- `resolve_at(dirfd: isize, path: &str) -> Result<String, Errno>`：`dirfd == AT_FDCWD` 或 `path` 以 `/` 开头时，基准为当前进程 `cwd`（无当前进程 `EBADF`）；否则把 `dirfd` 转为 `usize`（负值 `EBADF`），查当前进程 `FdKind::Dir { path, .. }`：无当前进程 `EBADF`，fd 不存在或非目录 `ENOTDIR`；最后 `normalize(&base, path)` 返回规范路径（不解析符号链接）。
- `get_fd_kind(fd: usize) -> Result<FdKind, Errno>`：克隆当前进程 `fd` 槽的 `FdKind`；无当前进程或槽为空/越界返回 `EBADF`。
- `set_file_offset(fd, offset)`：仅当当前 fd 为 `FdKind::File` 时更新 `offset`，否则无操作。

## 各处理函数行为

### 文件打开/关闭/复制/管道

- **`openat_impl`**（`args[0]=dirfd`、`args[1]=path`、`args[2]=flags`）：
  - 读取用户路径字符串（失败 `EFAULT`）；`flags = OpenFlags::from_bits_retain(args[2])`。
  - `flags & (TMPFILE|DIRECTORY) == TMPFILE|DIRECTORY`：忽略 `dirfd`/路径，取当前 pid（无则 `EBADF`），`seq = TMPFILE_SEQ.fetch_add(1)`，路径 `/tmp/.tmpfile-{pid}-{seq}`，`vfs.create_file` 失败返回 `EEXIST`，然后分配 `FdKind::File{path,offset:0,readable:true,writable:true}` 并返回 fd。
  - 否则 `canonical = resolve_at(dirfd, path)?`；`readable = (flags & ACCMODE) != WRONLY`；`writable = !(flags & ACCMODE).is_empty()`。
  - `DIRECTORY`：`is_dir(canonical)` 为真返回 `Dir{path,offset:0}`；否则 `exists` 为真返回 `ENOTDIR`，否则 `ENOENT`。
  - 非目录专用：`is_dir(canonical)` 为真返回 `Dir{path,offset:0}`；若 `exists`：`TRUNC` 置位则先 `truncate(canonical, 0)`，失败返回 `ENOENT`，成功后返回 `File{path,offset:0,readable,writable}`；若 `!exists && CREATE`：`create_file` 成功返回 `File` 否则 `ENOENT`；其余情况 `ENOENT`。
  - 最后 `proc.alloc_fd(kind)`（失败 `EBADF`/`EMFILE`/`ENOMEM`），返回 `fd as isize`。
- **`close_impl`**（`args[0]=fd`）：先 `get_fd_kind`，再 `proc.close_fd(fd)`（不存在 `EBADF`）；清除后按旧 kind 唤醒：`PipeRead(id)` → `wake_pipe_writers(id)`；`PipeWrite(id)` → `wake_pipe_readers(id)`；`Socket{read_id,write_id}` → `wake_pipe_writers(read_id)` 与 `wake_pipe_readers(write_id)`；其他无操作；返回 `Ok(0)`。net socket token fd 由 `net::api::dispatch` 优先处理（见 `net/api.md`）。
- **`dup_impl`**（`args[0]=old`）：复制 `FdKind` 并 `alloc_fd` 到最小空闲槽，返回新 fd。
- **`dup3_impl`**（`args[0]=old,args[1]=new`）：复制旧 kind 并 `proc.set_fd(new, kind)`（`new >= MAX_FDS` 时 `EBADF`，扩展表失败 `ENOMEM`）；不校验 `old==new`，不关闭旧目标；返回 `new`。
- **`pipe2_impl`**（`args[0]=user_int_pair`）：`vfs.create_pipe()`（未安装/失败 `ENOMEM`）；在当前进程分配 `PipeRead(id)`、`PipeWrite(id)`（写入端分配失败会关闭已分配的读端）；向 `user_int_pair` 写 8 字节（两个 `u32` 小端：读 fd、写 fd），拷贝失败 `EFAULT`；返回 `0`；忽略 flags。
- **`socketpair_impl`**（`args[0]=domain,args[1]=type,args[2]=protocol,args[3]=addr`）：要求 `domain == 1` 否则 `EAFNOSUPPORT`；要求 `type & 0xff == 1` 否则 `EOPNOTSUPP`；要求 `protocol == 0` 否则 `EPROTONOSUPPORT`；创建两条 VFS 管道 `queue_a`、`queue_b`，分配两个 `FdKind::Socket`：`fd_a = {read_id: queue_a, write_id: queue_b}`、`fd_b = {read_id: queue_b, write_id: queue_a}`（第二个失败关闭第一个）；向 `addr` 写两个 `u32` 小端 `fd_a,fd_b`（失败 `EFAULT`）；返回 `0`。管道 id 不在 net token 范围，因此其 `read`/`write`/`close` 由 `fs::api` 处理，`fcntl` 由 `fs` 通用逻辑处理。

### 读写、偏移与截断

- **`read_impl`**（`args[0]=fd,args[1]=buf,args[2]=len`）：`get_fd_kind` 后：
  - `Stdin` → `Ok(0)`；`Stdout`/`Stderr`/`Dir`/`PipeWrite` → `EBADF`。
  - `PipeRead(id) | Socket{read_id:id,..}`：分配 `min(len, 4096)` 零缓冲，`vfs.pipe_read(id, &mut buf)`（`None` → `EBADF`）；`count == 0` 时调用 `process::wait_pipe_read(id, addr, len)`（有写端则置 `WaitingPipe` 并记录 `PipeWait`；无写端不改状态），返回 `Ok(0)`；`count > 0` 时 `copy_to_user(addr, &buf[..count])`（失败 `EFAULT`，此时管道数据已消费），成功则 `wake_pipe_writers(id)`，返回 `Ok(count)`。
  - `File{path,offset,readable,..}`：`!readable` → `EBADF`；`read_at_user(path, offset, addr, len)`（1024 字节块；VFS `read_at` 返回 `None` → `ENOENT`；读 0 或短读停止；每块 `copy_to_user` 失败 `EFAULT`；溢出 `ERANGE`）；返回总字节数并把 fd 偏移设为 `offset + total`（`checked_add` 失败 `ERANGE`）。
- **`write_impl`**（`args[0]=fd,args[1]=buf,args[2]=len`）：`get_fd_kind` 后：
  - `Stdout`/`Stderr`：256 字节块 `copy_from_user` 后调用 `ostd::hal::console_write_bytes`，循环到 `len`，返回总字节数；不区分 stdout/stderr。
  - `File{path,offset,writable,..}`：`!writable` → `EBADF`；`write_at_user(path, offset, addr, len)`（512 字节块先 `copy_from_user` 再 `with_vfs(write_at)`，`None` → `ENOENT`，溢出 `ERANGE`）；返回总字节数并更新偏移。
  - `PipeWrite(id) | Socket{write_id:id,..}`：256 字节块循环：`copy_from_user` 后 `vfs.pipe_write(id, chunk)`（`None` → `EBADF`）；返回 `count == 0` 时：若当前总写入为 0，调用 `process::wait_pipe_write(id)`：有读端则置 `WaitingPipe`、记录写等待并把保存的 `ctx` sepc 回退 4 字节后返回 `Ok(0)`（调度器切走、唤醒后重试系统调用）；无读端返回 `Err(EPIPE)`；若已有部分写入则停止；每次 `count>0` 累加；循环结束后若 `total>0` 调用 `wake_pipe_readers(id)`；返回 `total`。
  - `Stdin`/`Dir`/`PipeRead` → `EBADF`。
- **`writev_impl`**（`args[0]=fd,args[1]=iov,args[2]=iovcnt`）：`iovcnt > 1024` → `EINVAL`；逐项 16 字节 `(base u64, len u64)` 小端，`iov` 起点偏移 `index*16` 溢出 `EINVAL` / `MemoryAddr::checked_add` 溢出 `EFAULT` / 拷贝失败 `EFAULT`；`len==0` 跳过；对每项构造 `SyscallArgs{args:[fd,base,len,0,0,0]}` 调用 `write_impl` 并累加；任一项错误立即返回；返回总和。不支持分散写失败回滚。
- **`pread64_impl`**（`args[0]=fd,args[1]=buf,args[2]=len,args[3]=offset`）：仅 `FdKind::File` 且 `readable`；否则 `EBADF`；调用 `read_at_user(path, offset, addr, len)`，不改 fd 偏移。
- **`pwrite64_impl`**（`args[0]=fd,args[1]=buf,args[2]=len,args[3]=offset`）：仅 `FdKind::File` 且 `writable`；否则 `EBADF`；调用 `write_at_user(path, offset, addr, len)`，不改 fd 偏移。
- **`fsync_impl`**（`args[0]=fd`）：`get_fd_kind(fd)?` 存在性校验后返回 `Ok(0)`（`fsync` 与 `fdatasync` 共用，不落盘）。
- **`truncate_impl`**（`args[0]=path,args[1]=len`）：读路径（`EFAULT`），`resolve_at(AT_FDCWD, path)`；`with_vfs(truncate(canonical,len))`：VFS 未安装/路径不存在 `ENOENT`；`true` → `Ok(0)`；`false` → `EINVAL`。
- **`ftruncate_impl`**（`args[0]=fd,args[1]=len`）：`get_fd_kind`；非 `File` → `EINVAL`；`!writable` → `EBADF`；`with_vfs(truncate(path,len))` 为 `None` → `ENOENT`；`true` → `Ok(0)`；`false` 且路径已不存在（`!with_vfs(|vfs| vfs.exists(&path)).unwrap_or(false)`）→ `Ok(0)`（源码注释：`shortcut: unlinked path-backed fd cannot resize data, accept for compatibility until inode refs`）；否则 `EINVAL`。
- **`lseek_impl`**（`args[0]=fd,args[1]=offset as isize,args[2]=whence`）：`File{path,offset:current,..}`：`size = metadata(path).size as isize`（元数据缺失按 0）；`whence 0` → `offset`，`1` → `current as isize + offset`，`2` → `size + offset`，其他 `EINVAL`；结果 `<0` → `EINVAL`；写入新偏移并返回 `Ok(next)`。`Dir{offset,..}` 直接返回 `Ok(offset as isize)`（忽略请求）；其他 `EINVAL`。

### 路径、目录与元数据

- **`getcwd_impl`**（`args[0]=buf,args[1]=size`）：取当前进程 `cwd`（无进程 `EINVAL`）；`size <= cwd.len()` → `ERANGE`；拷贝 cwd 字节并在末尾写 NUL（偏移溢出 `EFAULT`、拷贝失败 `EFAULT`）；返回 `cwd.len()+1`。
- **`chdir_impl`**（`args[0]=path`）：读路径；`resolve_at(AT_FDCWD,path)`；`with_vfs(is_dir)`（未安装 `ENOENT`）；非目录 `ENOENT`；设置当前进程 `cwd = canonical`；`Ok(0)`。
- **`mkdirat_impl`**（`args[0]=dirfd,args[1]=path`）：读路径；`resolve_at(dirfd,path)`；`with_vfs`（未安装经 `ok_or(EINVAL)`）：`exists` 时 `is_dir` 则 `Ok(0)` 否则 `EEXIST`；不存在则 `mkdir` 成功 `Ok(0)` 否则 `ENOENT`。
- **`unlinkat_impl`**（`args[0]=dirfd,args[1]=path,args[2]=flags`）：读路径；`resolve_at`；`flags & 0x200`（AT_REMOVEDIR）选择 `remove_dir` 否则 `unlink`；`with_vfs` 未安装/调用失败 `ENOENT`；返回 `true` 为 `Ok(0)` 否则 `ENOENT`。
- **`renameat_impl`**（`args[0]=olddirfd,args[1]=oldpath,args[2]=newdirfd,args[3]=newpath`）：读两条路径；分别 `resolve_at`；`with_vfs(rename)`（未安装/失败 `ENOENT`）；成功 `Ok(0)` 否则 `ENOENT`。
- **`renameat2_impl`**（`args[0..3]` 同上，`args[4]=flags`）：`flags != 0` → `EINVAL`；否则转发 `renameat_impl`。
- **`newfstatat_impl`**（`args[0]=dirfd,args[1]=path,args[2]=statbuf,args[3]=flags`）：读路径；路径为空：要求 `flags & 0x1000 != 0`（AT_EMPTY_PATH）否则 `EINVAL`；以 `dirfd as usize` 调 `get_fd_kind`：`Dir`/`File` 取 VFS `metadata`（缺失 `ENOENT`）并以 `rdev_for_path(&path)` 写 stat；`Stdin`/`Stdout`/`Stderr` 固定 `mode=0o020666,nlink=1,size=0,inode=0,rdev=0`；`PipeRead`/`PipeWrite` 固定 `0o010600`（其余 0）；`Socket` 固定 `0o140777`（其余 0）；写 stat 缓冲。非空路径：`resolve_at(dirfd, path)`、`metadata`（缺失 `ENOENT`）；写 stat 缓冲，`rdev = rdev_for_path(canonical)`。
- **`fstat_impl`**（`args[0]=fd,args[1]=statbuf`）：先 `get_fd_kind`，按 kind 取得 `(mode,nlink,size,inode,rdev)`：std 三 fd `(0o020666,1,0,0,0)`；管道 `(0o010600,1,0,0,0)`；socket `(0o140777,1,0,0,0)`；`Dir`/`File` 取 VFS `metadata`（缺失 `ENOENT`）与 `rdev_for_path(path)`；写 stat 缓冲。
- **`statx_impl`**（`args[0]=fd,args[1]=path,args[2]=flags,args[3]=mask(未用),args[4]=buf`）：读路径；`flags & 0x1000 != 0 && path.is_empty()` 时用 `fd_metadata(fd as usize)`（std/pipe/socket 固定模式同上但不含 rdev；Dir/File 取 metadata）；否则 `resolve_at(fd as isize, path)` 取 metadata（缺失 `ENOENT`）；写 256 字节 statx 缓冲（见下）。
- **`utimensat_impl`**（`args[0]=dirfd,args[1]=path,args[2]=times(未用),args[3]=flags`）：读路径；`path.is_empty() && flags & 0x1000 != 0` 时校验 `get_fd_kind(dirfd as usize)?` 后 `Ok(0)`；否则 `resolve_at(dirfd as isize, path)` 后 `with_vfs(exists)`（未安装/失败 `ENOENT`）存在 `Ok(0)` 否则 `ENOENT`；不修改时间。
- **`faccessat_impl`**（`args[0]=dirfd,args[1]=path,args[2]=mode(未用),args[3]=flags(未用)`；供 `FaccessAt` 与 `FaccessAt2`）：读路径；`resolve_at(dirfd as isize, path)`；`with_vfs(exists)`（未安装/失败 `ENOENT`）存在 `Ok(0)` 否则 `ENOENT`；无权限检查。
- **`getdents64_impl`**（`args[0]=fd,args[1]=buf,args[2]=len`）：`get_fd_kind` 要求 `Dir{path,offset}` 否则 `EBADF`；`with_vfs(list_dir(&path))`（未安装/失败 `ENOENT`）；构造 `all = [(".",true),("..",true)] + entries`；从 `offset` 起计算能放入 `len` 的完整记录数 `consumed` 与总字节 `write_len`，记录长度 `(19 + name.len() + 1 + 7) & !7`；`consumed == 0` 返回 `Ok(0)`；在当前进程 `space.with_user_write(buf, write_len, ...)` 中按记录写入：整条记录先清零，偏移 0 写 `u64 ino = all_index + 1`，偏移 8 写 `i64 0`（off），偏移 16 写 `u16 reclen`，偏移 18 写 `u8 d_type`（目录 `4`，其他 `8`），偏移 19 写名称字节（不含 NUL，尾部保留零）；返回写入字节数并把 Dir 的 `offset += consumed`；无地址空间/写失败 `EFAULT`。
- **`readlinkat`**：处理函数直接返回 `Err(Errno::EINVAL)`，不读取参数。

### 设备控制、文件系统信息与挂载

- **`ioctl_impl`**（`args[0]=fd,args[1]=request,args[2]=arg`）：`get_fd_kind`；仅 `FdKind::File` 且路径属于 `/dev/rtc`、`/dev/rtc0`、`/dev/misc/rtc` 时继续，否则 `ENOTTY`；`RTC_SET_TIME = 0x4024_700a` → `Ok(0)`；`RTC_RD_TIME = 0x8024_7009` → `arg == 0` 时 `EFAULT`，按 `ostd::hal::current_time_us()/1_000_000` 得秒数并写入 9 个 `i32` 小端字段（0..36 字节：秒 `%60`、分、时、`天+1`、0、70、4、0、0）到 `arg` 共 36 字节后 `Ok(0)`；其他请求对该路径返回 `Ok(0)`。
- **`statfs_impl`**（`args[0]=path,args[1]=buf`）：读路径；当前进程 `cwd`（无进程 `EBADF`）；`normalize(&cwd, path)`；`with_vfs(exists)`（未安装/失败 `ENOENT`）不存在 `ENOENT`；`write_statfs(buf)`；`Ok(0)`。
- **`fstatfs_impl`**（`args[0]=fd,args[1]=buf`）：`get_fd_kind(fd)?` 校验 fd 存在后 `write_statfs(buf)`；`Ok(0)`。
- **`mount_impl`**（`args[0]=source,args[1]=target,args[2]=fstype,args[3]=flags,args[4]=data` 中仅读前三个字符串）：任一路径读取失败 `EFAULT`；`resolve_at(AT_FDCWD, target)`；`with_vfs(is_dir)`（未安装/失败 `ENOENT`）为真 `Ok(0)`，否则 `ENOENT`；不执行实际挂载。
- **`umount2_impl`**（`args[0]=target,args[1]=flags`）：读目标字符串；`resolve_at(AT_FDCWD,target)`；`with_vfs(is_dir)` 为真 `Ok(0)` 否则 `ENOENT`；不执行实际卸载。

## 缓冲区布局常量

`write_stat(addr, mode, nlink, size, inode, rdev)` 写入 128 字节零缓冲并 `copy_to_user`：

| 偏移 | 宽度 | 字段 |
| --- | --- | --- |
| 0 | u64 | `st_dev = 1` |
| 8 | u64 | `st_ino = inode` |
| 16 | u32 | `st_mode = mode` |
| 20 | u32 | `st_nlink = nlink` |
| 32 | u64 | `st_rdev = rdev` |
| 48 | u64 | `st_size = size` |
| 56 | u32 | `st_blksize = 4096` |
| 64 | u64 | `st_blocks = size.div_ceil(512)` |

其余字节为 0。`rdev_for_path` 映射：`/dev/null → (1,3)`、`/dev/zero → (1,5)`、`/dev/random → (1,8)`、`/dev/urandom → (1,9)`、`/dev/tty → (5,0)`、`/dev/console → (5,1)`、RTC 路径（`/dev/rtc`、`/dev/rtc0`、`/dev/misc/rtc`）→ `(254,0)`，其他路径 0；编码为 `(major << 8) | minor`。

`statx_impl` 写入 256 字节零缓冲：

| 偏移 | 宽度 | 字段 |
| --- | --- | --- |
| 0 | u32 | `0x7ff` |
| 4 | u32 | `4096` |
| 16 | u32 | `nlink` |
| 20 | u32 | `0` |
| 24 | u32 | `0` |
| 28 | u16 | `mode as u16` |
| 32 | u64 | `inode` |
| 40 | u64 | `size` |
| 48 | u64 | `size.div_ceil(512)` |

`write_statfs` 写入 120 字节零缓冲（`u64` 字段）：

| 偏移 | 值 | 偏移 | 值 |
| --- | --- | --- | --- |
| 0 | `0xef53` | 8 | `PAGE_SIZE` (4096) |
| 16 | `8192` | 24 | `4096` |
| 32 | `4096` | 40 | `1024` |
| 48 | `1024` | 56 | `0` |
| 64 | `255` | 72 | `PAGE_SIZE` (4096) |

`ppoll_impl`（`Ppoll=73`）当前语义：

- 参数：`args[0]=fds`（每项 8 字节：`fd: i32 LE`、`events: u16 LE`、用户写回 `revents: u16 LE`）、`args[1]=nfds`、`args[2]=timeout`（`timespec` 指针或 0）、`args[3]=sigmask`（未用）。`nfds > 4096` → `EINVAL`。
- 超时解析：`args[2]==0` 为无限等待；否则读取 16 字节 `timespec`（`sec: i64 LE`、`nsec: i64 LE`，拷贝失败 `EFAULT`），`sec < 0 || nsec < 0 || nsec >= 1_000_000_000` → `EINVAL`；`timeout_ms = sec.saturating_mul(1000).saturating_add(ceil(nsec/1_000_000))`（`None` 表示无限）。
- 读/写就绪：先读取当前进程的 `poll_active` 与 `poll_deadline_ms`；`active` 时沿用已存 `poll_deadline_ms`（`0` 无限），否则 `deadline_ms = timeout_ms.map(|ms| now_ms.saturating_add(ms)).unwrap_or(0)`。
- 每个 fd 读取 8 字节（偏移溢出 `EINVAL`、地址溢出/读取失败 `EFAULT`）；`fd < 0` → `revents=0`；`get_fd_kind` 不存在 → `0x20`（POLLNVAL）；否则按 `ppoll_revents(kind, events)` 计算 `revents`（`POLLIN=0x1`, `POLLOUT=0x4`, `POLLERR=0x8`, `POLLHUP=0x10`, `POLLNVAL=0x20`）：
  - `FdKind::PipeRead(id)`：`pipe_poll(id)` 为 `None` → `POLLNVAL`；请求 `POLLIN` 且 `readable` → 置 `POLLIN`；`!has_pipe_writer(id)` → 另置 `POLLHUP`。
  - `FdKind::PipeWrite(id)`：`pipe_poll(id)` 为 `None` → `POLLNVAL`；`!has_pipe_reader(id)` → `POLLERR`；否则请求 `POLLOUT` 且 `writable` → `POLLOUT`，否则 `0`。
  - `FdKind::Socket { read_id, write_id }` 且 `!net::is_token(write_id)`（socketpair）：`pipe_poll(read_id)` 为 `None` → `POLLNVAL`；请求 `POLLIN` 且 `readable` 置 `POLLIN`，`!has_pipe_writer(read_id)` 置 `POLLHUP`，`!has_pipe_reader(write_id)` 置 `POLLERR`，否则请求 `POLLOUT` 且 `pipe_poll(write_id).writable` 置 `POLLOUT`。
  - 其他 fd（net socket、stdin/stdout/stderr、普通文件、目录）：直接返回 `events & (POLLIN | POLLOUT)`（请求即就绪，无真实文件/socket 状态检查）。
- 写回与阻塞：计数 `revents != 0` 的项为 `ready`；若 `ready > 0` 或 `deadline_ms != 0 && now_ms >= deadline_ms`，`active` 时调用 `clear_poll_wait()`，将全部 `revents` 写回用户（失败 `EFAULT`）并返回 `Ok(ready)`。否则若 `!active` 调用 `begin_poll_wait(deadline_ms)`；随后调用 `block_waiting_poll()`：成功返回 `Ok(0)`（进程置 `WaitingPoll` 并把保存 `ctx` 的 `sepc` 回退 4 字节，由 `wake_poll_waiters`/timer 唤醒后重跑本 syscall），失败（无任务/进程）返回 `Err(EINVAL)`。
- `sigmask` 未使用；`ppoll` 不检查 `fd` 的事件位是否合法，仅保留上述位；阻塞等待在 `task/process.md` 的 `WaitingPoll`/`poll_active` 机制中描述；信号打断返回 `EINTR`。
- `sys_msync`（`Msync=227`）忽略参数直接返回 `Ok(0)`（无回写/同步实现）。
