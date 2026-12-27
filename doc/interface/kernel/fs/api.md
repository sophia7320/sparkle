# `kernel::fs::api`

源文件：`fs/api.rs`。通过 `#[syscall_api] mod handlers { ... }` 生成 `pub enum Syscall`（41 个变体）、`pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>`，并 `pub use handlers::*` 导出全部处理函数，签名为 `pub fn sys_*(args: &SyscallArgs) -> SyscallResult`。实现位于私有 `sys_impl`，经 `use sys_impl::*`（模块内可见）调用，不属于公开 API。fd 槽表、打开文件描述与就绪判定见 [fd.md](fd.md)；VFS trait 见 [vfs.md](vfs.md)。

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
| 65 | `Readv` / `sys_readv` | `handlers::sys_readv`（内联） |
| 66 | `Writev` / `sys_writev` | `handlers::sys_writev`（内联） |
| 67 | `Pread64` / `sys_pread64` | `pread64_impl` |
| 68 | `Pwrite64` / `sys_pwrite64` | `pwrite64_impl` |
| 72 | `Pselect6` / `sys_pselect6` | `pselect6_impl` |
| 73 | `Ppoll` / `sys_ppoll` | `ppoll_impl` |
| 78 | `Readlinkat` / `sys_readlinkat` | `readlinkat_impl` |
| 79 | `NewFstatat` / `sys_newfstatat` | `newfstatat_impl` |
| 80 | `Fstat` / `sys_fstat` | `fstat_impl` |
| 82 | `Fsync` / `sys_fsync` | `fsync_impl` |
| 83 | `Fdatasync` / `sys_fdatasync` | `fsync_impl` |
| 88 | `UtimensAt` / `sys_utimensat` | `utimensat_impl` |
| 198 | `Socket` / `sys_socket` | `socket_impl`（包装 `net::api::dispatch(198)` 并应用 CLOEXEC/NONBLOCK） |
| 199 | `SocketPair` / `sys_socketpair` | `socketpair_impl` |
| 227 | `Msync` / `sys_msync` | 恒 `Ok(0)` |
| 276 | `RenameAt2` / `sys_renameat2` | `renameat2_impl` |
| 291 | `Statx` / `sys_statx` | `statx_impl` |
| 439 | `FaccessAt2` / `sys_faccessat2` | `faccessat_impl` |

## 路径解析与打开

私有常量：`AT_FDCWD: isize = -100`、`AT_EMPTY_PATH = 0x1000`、`UTIME_NOW = (1 << 30) - 1`、`UTIME_OMIT = (1 << 30) - 2`；`static TMPFILE_SEQ: AtomicUsize`（初值 1）。私有 `OpenFlags: usize` bitflags（`from_bits_retain`）：`WRONLY=0x1`、`ACCMODE=0x3`、`CREATE=0x40`、`TRUNC=0x200`、`NONBLOCK=0x800`、`CLOEXEC=0x80000`、`DIRECTORY=0x10000`、`TMPFILE=0x400000`；其他位保留但不解释。

私有 `resolve_at(dirfd: isize, path: &str) -> Result<String, Errno>`：

- `dirfd == AT_FDCWD` 或 `path` 以 `/` 开头时，以当前进程 `cwd` 为基准；无当前进程 `EBADF`。
- 否则将 `dirfd` 转为 `usize`（负值 `EBADF`），在当前进程 `FdTable::get(fd)` 取对象：无当前进程 `EBADF`，槽为空 `ENOTDIR`；仅 `FileObject::Dir(desc)` 可用 `desc.path().ok_or(ENOTDIR)?`（脱链目录路径为 `None` 得 `ENOTDIR`），其他对象 `ENOTDIR`。
- 返回 `normalize(&base, path)` 词法规范化路径，不解析符号链接。

公开处理函数：

- **`sys_openat`**（`args[0]=dirfd,args[1]=path,args[2]=flags`）：
  - 读取用户路径（`read_user_cstring`，失败 `EFAULT`）；`flags = OpenFlags::from_bits_retain(args[2])`。
  - `TMPFILE` 且 `DIRECTORY` 均置位：忽略 `dirfd/path`，取当前 pid（无进程 `EBADF`），`seq = TMPFILE_SEQ.fetch_add(1)`，路径 `format!("/tmp/.tmpfile-{pid}-{seq}")`；`with_vfs(|vfs| vfs.create_file(&path))` 失败返回 `EEXIST`；随后 `vfs.unlink(&path)` 删除该路径并把移交的 `(data, meta)` 交给 `FileDescription::new_file(path, true, true)` 与 `fd::detach_path` 形成匿名脱链快照，使 `/tmp` 不残留临时文件；`NONBLOCK` 时对其 `set_flags(O_NONBLOCK)`，`fd::alloc_current` 分配 fd，若 `CLOEXEC` 则 `set_cloexec_current(fd, true)`，返回 fd。
  - 否则 `canonical = resolve_at(dirfd, path)?`；`readable = (flags & ACCMODE) != WRONLY`，`writable = !(flags & ACCMODE).is_empty()`。
  - 在 `with_vfs` 闭包中（未安装返回 `ENOENT`）：先调用一次 `metadata(canonical)`；`DIRECTORY` 要求结果为目录（非目录 `ENOTDIR`、缺失 `ENOENT`）；非 `DIRECTORY` 时目录结果返回目录，文件结果在 `TRUNC` 置位时调用 `truncate(canonical,0)`（失败 `ENOENT`）并返回文件；缺失且 `CREATE` 时调用 `create_file`（失败 `ENOENT`），否则 `ENOENT`。
  - 创建 `FileDescription::new_file(path, readable, writable)`（`NONBLOCK` 时调用 `set_flags(O_NONBLOCK)`）包装为 `FileObject::File`，或创建 `FileObject::Dir(FileDescription::new_dir(path))`；调用 `fd::alloc_current`（无当前进程 `EBADF`，受 `RLIMIT_NOFILE` 约束，达到上限/内存错误透传）；`CLOEXEC` 置位时调用 `fd::set_cloexec_current(fd, true)`；返回 fd。
- **`sys_close`**（`args[0]=fd`）：调用 `fd::close_current(fd)`；失败 `EBADF`，成功唤醒关闭事件并返回 `0`。
- **`sys_dup`**：`fd::dup_current(old)` 返回新 fd（新槽共享同一打开文件描述/对象）；`sys_dup3`：`fd::dup3_current(old,new)`（`old==new` 原样返回；覆盖目标时关闭事件在锁外唤醒；目标 `>= MAX_FDS` `EBADF`），若 `args[2] & O_CLOEXEC != 0` 则对 `new_fd` 调用 `fd::set_cloexec_current(new_fd, true)`。
- **`sys_fcntl`**（`args[0]=fd,args[1]=cmd,args[2]=arg`）：调用 `fd::fcntl_current(fd,cmd,arg)`；`F_DUPFD`/`F_DUPFD_CLOEXEC` 按 `RLIMIT_NOFILE` 限制分配 fd，`F_GETFD`/`F_SETFD` 读写每槽 `FD_CLOEXEC`，`F_GETFL`/`F_SETFL` 操作 `FileDescription.flags`、`SocketPair` 共享标志或 net socket 标志；具体见 `fd.md`。
- **`sys_pipe2`**（`args[0]=user_int_pair,args[1]=flags`）：`cloexec = args[1] & O_CLOEXEC != 0`；`with_vfs(|vfs| vfs.create_pipe())` 失败/未安装 `ENOMEM`；在当前进程 `FdTable` 以 `fd::alloc_in` 分配 `PipeRead(id)` 与 `PipeWrite(id)`（均带 `cloexec`；写端失败关闭读槽并透传错误，受 `RLIMIT_NOFILE` 约束）；向用户地址写 8 字节两个 `u32` 小端（读 fd、写 fd），复制失败 `EFAULT`；返回 `0`；`O_NONBLOCK` 等其他 flags 不解释。
- **`sys_socket`**（`args[0]=domain,args[1]=type,args[2]=protocol`）：先调用 `net::api::dispatch(198, args)`（失败 `ENOSYS`），将返回 fd 转为 `usize`；`type & SOCK_CLOEXEC != 0` 时对 fd `set_cloexec_current(fd, true)`；`type & SOCK_NONBLOCK != 0` 时取当前 `FileObject::Socket(token)` 并对 socket 设置 `O_NONBLOCK`；返回原 fd。
- **`sys_socketpair`**（`args[0]=domain,args[1]=type,args[2]=protocol,args[3]=addr`）：要求 `domain == 1` 否则 `EAFNOSUPPORT`；`type & 0xff == 1` 否则 `EOPNOTSUPP`；`protocol == 0` 否则 `EPROTONOSUPPORT`；`cloexec = type & SOCK_CLOEXEC != 0`；初始共享标志 `2 | O_NONBLOCK`（当 `SOCK_NONBLOCK` 置位）；`with_vfs` 创建两条管道 `queue_a/queue_b`（失败 `ENOMEM`）；以 `fd::alloc_in(..., cloexec)` 分配两个 `SocketPair`（各自独立 `Arc<AtomicUsize>` 共享标志，方向相反），第二个失败关闭第一个；向 `addr` 写两个 `u32` 小端 fd，失败 `EFAULT`；返回 `0`。socketpair 使用 VFS 管道队列实现，非 net token。

## 读写、偏移与截断

- **`sys_read`**（`fd,addr,len`）：调用 `fd::read_current`。`Stdin → 0`；`Stdout/Stderr/Dir/PipeWrite → EBADF`；`File` 使用共享偏移 `read_at`（路径按 1024 字节块 VFS `read_at`，路径缺失 `ENOENT`，脱链读保留数据）；`PipeRead`/`SocketPair.read_id` 读管道（空读触发 `wait_pipe_read` 返回 `0`，`SocketPair` 带 `O_NONBLOCK` 时返回 `EAGAIN`，读到数据唤醒写者）；`Socket(token)` 经 `net::api::socket_read` 使用 UDP/TCP 接收路径。
- **`sys_write`**（`fd,addr,len`）：调用 `fd::write_current`。`Stdout/Stderr` 按 256 字节块写控制台并调用 `suppress_resched`；`File` 使用共享偏移 `write_at`（路径按 512 字节块 VFS `write_at`，脱链写保留数据并更新 `meta.size`）；`PipeWrite`/`SocketPair.write_id` 写管道（无空间且首字节未写时 `SocketPair` 带 `O_NONBLOCK` 返回 `EAGAIN`，否则进入 `wait_pipe_write` 并将 `ctx` 回退 4 字节重试，无读端 `EPIPE`；写入后唤醒读者并请求重调度）；`Socket(token)` 经 `net::api::socket_write`。`Stdin/Dir/PipeRead → EBADF`。
- **`sys_readv`**（`fd,iov,iovcnt`）：`iovcnt > 1024 → EINVAL`；逐项读 16 字节 `(base: u64 LE, len: u64 LE)`（索引偏移溢出 `EINVAL`、地址溢出/拷贝失败 `EFAULT`）；`len==0` 跳过；构造 `SyscallArgs{args:[fd,base,len,0,0,0]}` 调用 `read_impl` 并累加，任一项错误立即返回；单次读取返回 `<=0` 或不足请求长度时提前结束。
- **`sys_writev`**（`fd,iov,iovcnt`）：`iovcnt > 1024 → EINVAL`；逐项读 16 字节 `(base: u64 LE, len: u64 LE)`（索引偏移溢出 `EINVAL`、地址溢出/拷贝失败 `EFAULT`）；`len==0` 跳过；构造 `SyscallArgs{args:[fd,base,len,0,0,0]}` 调用 `write_impl` 并累加，任一项错误立即返回；无分散写回滚。
- **`sys_pread64` / `sys_pwrite64`**（`fd,addr,len,offset`）：分别调用 `fd::pread_current` / `fd::pwrite_current`；仅 `FileObject::File(desc)` 可用，否则 `EBADF`；在显式偏移读写且不修改共享偏移；访问模式和范围错误同 `FileDescription`。
- **`sys_truncate`**（`path,len`）：读路径（`EFAULT`）、`resolve_at(AT_FDCWD,path)`；`with_vfs(|vfs| vfs.truncate(&canonical,len)).ok_or(ENOENT)?`；`true → Ok(0)`，`false → EINVAL`。
- **`sys_ftruncate`**（`fd,len`）：调用 `fd::ftruncate_current`；非 File `EINVAL`，不可写 `EBADF`，路径缺失 `ENOENT`/VFS 失败 `EINVAL`，脱链描述调整保留数据并返回 `0`。
- **`sys_lseek`**（`fd,offset as isize,whence`）：调用 `fd::lseek_current`；`File` 按 `whence` 使用共享偏移与当前大小（`0=SET,1=CUR,2=END`），`Dir` 返回当前偏移，其他 `EINVAL`；具体溢出/路径缺失规则见 `fd.md`。
- **`sys_fsync` / `sys_fdatasync`**：`fd::current_object(fd)?` 校验 fd 存在后返回 `Ok(0)`，不执行落盘。

## 路径、目录与元数据

- **`sys_getcwd`**（`buf,size`）：取当前进程 `cwd`（无进程 `EINVAL`）；`size <= cwd.len()` 返回 `ERANGE`；拷贝路径字节并写结尾 NUL（地址溢出/拷贝失败 `EFAULT`），返回 `cwd.len()+1`。
- **`sys_chdir`**（`path`）：读路径、`resolve_at(AT_FDCWD,path)`；`with_vfs(is_dir)`（未安装 `ENOENT`）为假 `ENOENT`；设置当前进程 `cwd = canonical`，返回 `0`。
- **`sys_mkdirat`**（`dirfd,path`）：读路径、`resolve_at`；`with_vfs` 中已存在且为目录返回 `0`，存在但非目录 `EEXIST`，不存在则 `mkdir` 成功 `0` 否则 `ENOENT`；VFS 未安装 `EINVAL`。
- **`sys_unlinkat`**（`dirfd,path,flags`）：读路径、`resolve_at`；`open = fd::has_open_path(&canonical)`；`with_vfs` 中按 `flags & 0x200`（`AT_REMOVEDIR`）调用 `vfs.remove_dir` 否则 `vfs.unlink`（未安装或删除失败 `ENOENT`）；`vfs.unlink` 直接返回移交所有权的 `(data, meta)`，仅当 `open` 为真时交给 `fd::detach_path(&canonical, data, meta)` 使该路径所有 live 打开描述切换到共享脱链快照（`meta.nlink.saturating_sub(1)`），返回 `0`；未打开路径丢弃移交数据。快照不复制文件内容。
- **`sys_renameat`**（`olddirfd,oldpath,newdirfd,newpath`）：读两条路径、分别 `resolve_at`；`with_vfs(|vfs| vfs.rename(&old,&new))`（未安装 `ENOENT`）；失败 `ENOENT`；成功调用 `fd::rename_path(&old,&new)` 更新 live 文件/目录打开描述的路径与登记表（含旧路径子项前缀），返回 `0`。`sys_renameat2` 若 `args[4] != 0` 返回 `EINVAL`，否则转发 `renameat`。
- **`sys_fstat`**（`fd,buf`）：调用 `fd::stat_current(fd)?`，以 `stat.source_path` 经 `rdev_for_path` 求 `rdev`，按 `write_stat` 写 128 字节；返回值 `0`。
- **`sys_newfstatat`**（`dirfd,path,buf,flags`）：读路径（`EFAULT`）；路径为空时要求 `flags & 0x1000`（`AT_EMPTY_PATH`）非零否则 `EINVAL`，调用 `fd::stat_current(dirfd as usize)?` 并以返回的 `source_path` 计算 `rdev`；非空路径 `resolve_at(dirfd,path)??` 后 `with_vfs(metadata)`（未安装/缺失 `ENOENT`），以 `canonical` 计算 `rdev`；写 stat 缓冲。
- **`sys_statx`**（`fd,path,flags,mask,buf`）：读路径（`EFAULT`）；`flags & AT_EMPTY_PATH` 且路径为空时用 `fd::stat_current(fd)`；否则 `resolve_at(fd as isize,path)` 并取 VFS `metadata`（缺失 `ENOENT`）；写 256 字节 statx 缓冲，含 `atime`/`ctime`/`mtime` 与 `stx_rdev_major/minor`（由源路径或规范化路径经 `rdev_for_path` 计算）；`stx_dev_major/minor` 写 0。`mask` 未用。
- **`sys_utimensat`**（`dirfd,path,times,flags`）：`times == 0` 视为 `(Some(now), Some(now))`；否则读取两个 16 字节 `timespec`（`sec: i64 LE, nsec: i64 LE`，地址溢出/拷贝失败 `EFAULT`）；每项 `nsec == UTIME_NOW`（`(1<<30)-1`）表示当前时间，`nsec == UTIME_OMIT`（`(1<<30)-2`）表示保持不变（`None`），其他 `0..1_000_000_000` 为显式时间，其余 `EINVAL`。`path` 指针为 0 时对 `dirfd` 对应的当前进程 fd 调用 `fd::set_times_current`；路径为空串时要求 `flags & AT_EMPTY_PATH != 0`，否则 `ENOENT`，随后同样按 fd 设置时间；否则读路径、`resolve_at(dirfd, path)`，`with_vfs(exists)` 为假时若路径存在非目录祖先返回 `ENOTDIR`，否则 `ENOENT`；存在时调用 `with_vfs(|vfs| vfs.set_times(&canonical, atime, mtime))`，返回 `0`。时间更新语义由 `Vfs::set_times`/`FileDescription::set_times` 定义（任一 `Some` 时 `ctime` 更新为当前时间）。
- **`sys_faccessat` / `sys_faccessat2`**：读路径、`resolve_at`；`with_vfs(exists)`（未安装/失败 `ENOENT`）；存在 `0`，否则 `ENOENT`；`mode`/`flags` 未用，无权限检查。
- **`sys_getdents64`**（`fd,buf,len`）：`fd::current_object(fd)?` 必须为 `FileObject::Dir(desc)` 否则 `EBADF`；取 `desc.path().ok_or(EBADF)?`（脱链目录无路径）与 `desc.offset()`；`with_vfs(list_dir(path))`（未安装/失败 `ENOENT`）；拼接 `[(".",true),("..",true)] + entries`；按每条记录长度 `record_len = (19 + name.len() + 1 + 7) & !7` 从 `offset` 起计算可放入 `len` 的 `consumed` 条记录与 `write_len`；`consumed==0` 返回 `0`；在当前进程地址空间用 `space.with_user_write(buf, write_len, ...)` 写记录：整条先清零，偏移 0 写 `ino = all_index + 1`（`u64 LE`，`all_index` 为拼接列表下标）、偏移 8 写 `0i64 LE`、偏移 16 写 `reclen u16 LE`、偏移 18 写 `d_type`（目录 `4`，其他 `8`）、偏移 19 写名称字节（不含 NUL，尾部保留零）；写失败 `EFAULT`；成功后 `desc.advance(consumed)`，返回写入字节数。无地址空间/进程 `EFAULT`。
- **`sys_readlinkat`**（`dirfd,path,buf,bufsiz`）：读取用户路径（`EFAULT`），`resolve_at(dirfd,path)` 并检查 VFS `metadata`：路径不存在返回 `ENOENT`，存在返回 `EINVAL`（未实现符号链接读取，不写用户缓冲）。
- **`sys_msync`**：忽略参数返回 `Ok(0)`（无写回/同步实现）。

### stat/statfs 缓冲区

`write_stat(addr, mode, nlink, size, inode, rdev, atime, mtime, ctime)` 写 128 字节零缓冲后 `copy_to_user`（失败 `EFAULT`）：

| 偏移 | 宽度 | 字段 | 值/来源 |
| --- | --- | --- | --- |
| 0 | u64 | `st_dev` | `1` |
| 8 | u64 | `st_ino` | `inode` |
| 16 | u32 | `st_mode` | `mode` |
| 20 | u32 | `st_nlink` | `nlink` |
| 32 | u64 | `st_rdev` | `rdev` |
| 48 | u64 | `st_size` | `size` |
| 56 | u32 | `st_blksize` | `4096` |
| 64 | u64 | `st_blocks` | `size.div_ceil(512)` |
| 72 | i64 ×2 | `st_atime`/`st_atime_nsec` | `atime.sec` / `atime.nsec`（各 8 字节 LE） |
| 88 | i64 ×2 | `st_mtime`/`st_mtime_nsec` | `mtime.sec` / `mtime.nsec` |
| 104 | i64 ×2 | `st_ctime`/`st_ctime_nsec` | `ctime.sec` / `ctime.nsec` |

`rdev_for_path` 的 `(major,minor)` 映射（编码 `(major << 8) | minor`）：`/dev/null → (1,3)`、`/dev/zero → (1,5)`、`/dev/random → (1,8)`、`/dev/urandom → (1,9)`、`/dev/tty → (5,0)`、`/dev/console → (5,1)`、`/dev/rtc`/`/dev/rtc0`/`/dev/misc/rtc → (254,0)`、其他 `0`。脱链文件经 `FdStat.source_path` 保留原设备路径，因此仍能计算 rdev。

`statx` 写 256 字节零缓冲（失败 `EFAULT`）：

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
| 64 | u64 | `atime.sec` |
| 72 | u32 | `atime.nsec` |
| 96 | u64 | `ctime.sec` |
| 104 | u32 | `ctime.nsec` |
| 112 | u64 | `mtime.sec` |
| 120 | u32 | `mtime.nsec` |
| 128 | u32 | `rdev >> 8`（`stx_rdev_major`） |
| 132 | u32 | `rdev & 0xff`（`stx_rdev_minor`） |
| 136 | u32 | `0`（`stx_dev_major`） |
| 140 | u32 | `0`（`stx_dev_minor`） |

`write_statfs` 写 120 字节零缓冲（失败 `EFAULT`，`u64` 字段）：

| 偏移 | 值 | 偏移 | 值 |
| --- | --- | --- | --- |
| 0 | `0xef53` | 8 | `PAGE_SIZE`（4096） |
| 16 | `8192` | 24 | `4096` |
| 32 | `4096` | 40 | `1024` |
| 48 | `1024` | 56 | `0` |
| 64 | `255` | 72 | `PAGE_SIZE`（4096） |

## 设备控制、文件系统信息与挂载

- **`sys_ioctl`**（`fd,request,arg`）：`fd::current_object(fd)?` 必须为 `FileObject::File(desc)`，否则 `ENOTTY`；用 `desc.source_path()`（脱链后仍保留原路径）判断是否为 `/dev/rtc`、`/dev/rtc0`、`/dev/misc/rtc`，不是则 `ENOTTY`；`RTC_SET_TIME = 0x4024_700a` 返回 `0`；`RTC_RD_TIME = 0x8024_7009`：`arg == 0` 返回 `EFAULT`，取 `current_time_us()/1_000_000` 秒，写 36 字节 9 个 `i32 LE`：`[秒%60, (秒/60)%60, (秒/3600)%24, 秒/86400+1, 0, 70, 4, 0, 0]`；该 RTC 路径的其他请求返回 `0`。
- **`sys_statfs`**（`path,buf`）：读路径（`EFAULT`）；取当前进程 `cwd`（无进程 `EBADF`）；`normalize(&cwd,path)`；`with_vfs(exists)`（未安装/失败 `ENOENT`）不存在 `ENOENT`；写 statfs 缓冲返回 `0`。
- **`sys_fstatfs`**（`fd,buf`）：`fd::current_object(fd)?` 校验存在后写 statfs 缓冲返回 `0`。
- **`sys_mount`**（`source,target,fstype,flags,data`）：读取 `args[0..3]` 三个用户路径串（失败 `EFAULT`，data/flags 未用）；`resolve_at(AT_FDCWD,target)`；`with_vfs(is_dir)`（未安装/失败 `ENOENT`）为真返回 `0` 否则 `ENOENT`；不执行实际挂载。
- **`sys_umount2`**（`target,flags`）：读目标路径（`EFAULT`），`resolve_at(AT_FDCWD,target)`；`with_vfs(is_dir)`（未安装/失败 `ENOENT`）为真返回 `0` 否则 `ENOENT`；不执行实际卸载。

## `pselect6` 与 `ppoll`

常量/辅助：`timespec_to_ms(addr)`：`addr==0` 返回 `Ok(None)`；读取 16 字节 `(sec: i64 LE, nsec: i64 LE)`（`EFAULT`）；`sec < 0 || nsec < 0 || nsec >= 1_000_000_000 → EINVAL`；返回 `Some(sec*1000 + ceil(nsec/1_000_000))` 毫秒（饱和）。`read_fdset(ptr, words)` 读取 `words*8` 字节用户位图（`ptr==0` 或 `words==0` 返回全 0 向量，读取失败 `EFAULT`）；`write_fdset(ptr, bits, words)` 写回位图（`ptr==0` 或 `words==0` 直接 `Ok`，拷贝失败 `EFAULT`）。

- **`sys_pselect6`**（`args[0]=nfds,args[1]=readfds,args[2]=writefds,args[3]=exceptfds,args[4]=timeout_ptr,args[5]=sigmask` 未用）：
  - `nfds > 4096 → EINVAL`；`words = nfds.div_ceil(64)`；解析 `timeout = timespec_to_ms(args[4])?`；分别读取读/写用户位图（指针为 0 视为全 0）；`current_pid_value().ok_or(EINVAL)?` 检查当前进程；`now = current_time_ms()`。`active = process::poll_wait_active()`；`deadline = if active { let stored = process::poll_wait_deadline_ms(); (stored != 0).then_some(stored) } else { timeout.map(|ms| now.saturating_add(ms)) }`（`None` 表示无限等）。
  - 通过 `with_current_process` 收集 `infos: Vec<Option<FileObject>> = fd in 0..nfds` 的 `proc.fds.get(fd)`（无当前进程时全 `None`）。对每个 fd，仅当对应位在读/写位图中且至少请求一位：读出/写就绪调用 `fd::select_ready(object, want_read, want_write)`（缺失 fd 均 false；`PipeRead`/`PipeWrite`/`SocketPair` 使用 `pipe_poll`/`has_pipe_writer`/`has_pipe_reader`；`Socket(token)` 使用 `net::api::socket_select_ready`；其他 `File`/`Dir`/std 返回请求即就绪）；设置 `read_out`/`write_out` 对应位，任一就绪按 fd 计数一次 `ready`。
  - `expired = deadline.is_some_and(|d| now >= d)`；若 `ready > 0 || expired || timeout == Some(0)`：`active` 时调用 `process::clear_poll_wait()`；分别写回 `readfds`/`writefds`（非 0 指针）；`exceptfds` 非 0 时写回全零位图；`ready > 0` 时调用 `process::yield_current()`；返回 `Ok(ready as isize)`。
  - 否则若 `!active` 调用 `process::begin_poll_wait(deadline.unwrap_or(0))`，随后调用 `process::block_retry_until(deadline.unwrap_or(0))` 使当前进程进入 `WaitingFutex + net::WAKE_ID` 并回退 `ctx` 4 字节；唤醒后重入本 syscall，`active` 为真并按保存的 poll deadline 判断是否过期，就绪/过期后写回并返回。`sigmask`、`except` 监控、fd 错误码（如 EBADF）均未设置/实现；仅 `exceptfds` 清零写回。
- **`sys_ppoll`**（`args[0]=fds_ptr,args[1]=nfds,args[2]=timeout_ptr,args[3]=sigmask` 未用）：
  - `nfds > 4096 → EINVAL`；`timeout_ms = timespec_to_ms(args[2])?`；`active = poll_wait_active()`；`now_ms = current_time_ms()`；`deadline_ms = if active { poll_wait_deadline_ms() } else { timeout_ms.map(|ms| now_ms.saturating_add(ms)).unwrap_or(0) }`（`0` 表示无限等）。
  - 逐项读取 8 字节用户 pollfd：`fd: i32 LE`（偏移 0..4）、`events: u16 LE`（偏移 4..6）、`revents` 写回偏移 6..8。地址索引乘 8 溢出 `EINVAL`、地址溢出/读取失败 `EFAULT`。`fd < 0` 时 `revents=0`；否则 `fd::current_object(fd as usize)`：失败（含无当前进程/槽空）`POLLNVAL`；成功调用 `fd::poll_revents(&object, events)`（`PipeRead`/`PipeWrite`/`SocketPair`/`Socket`/其他语义见 `fd.md`；net socket 经 `net::api::socket_select_ready` 返回读/写就绪，普通文件/std 为 `events & (POLLIN|POLLOUT)`，管道返回 `POLLIN/POLLOUT/POLLHUP/POLLERR/NVAL`）。`revents != 0` 的项计入 `ready`。
  - `expired = deadline_ms != 0 && now_ms >= deadline_ms`；若 `ready > 0 || expired`：`active` 时 `process::clear_poll_wait()`；写回所有项的新 `revents`（`EFAULT`），返回 `Ok(ready as isize)`。
  - 否则若 `!active` 调用 `process::begin_poll_wait(deadline_ms)`，随后 `process::block_waiting_poll()`：成功置当前进程 `WaitingPoll` 并将 `ctx` 回退 4 字节，返回 `Ok(0)`；无任务管理器/当前进程返回 `Err(EINVAL)`。唤醒后重跑本 syscall。
  - `sigmask` 未使用；不验证 `events` 中未知位；等待被信号打断时由调度/信号路径返回 `EINTR`。

## 锁与零成本说明

- `with_vfs` 本身不持有全局锁；`RootFs` 按路径取得的组件锁在组件调用期间持有（`ProcFs` 锁内可进入 `TASK_MANAGER`）；`fd::*` 操作在释放 `TASK_MANAGER` 后访问 `FileDescription`（锁顺序见 `fd.md`）；`unlinkat`/`renameat` 在 `with_vfs` 返回后调用 `fd::detach_path`/`rename_path`；`getdents64` 持有任务锁期间调用 `SharedSpace::with_user_write`（`TASK_MANAGER -> SharedSpace`），之后在锁外 `desc.advance`。
- fd 操作、poll/select 就绪均通过 `fs::fd` 转发；槽表、打开文件描述与就绪判定类型见 `fd.md`。
- 零成本：`dispatch` 为宏生成的编译期 `match`；`fd::current_object`/`FdTable` 只做槽表查询与 `FileObject` 克隆（`Arc` 计数），无动态 trait 分派或额外全局表扫描；stat/statfs/statx/ioctl 使用固定栈缓冲；`pselect6`/`ppoll` 使用 Vec 位图或条目缓冲并有 `4096` fd 上限。
