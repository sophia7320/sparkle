# VFS 与文件系统实现

[架构总览](../README.md) / [文件系统](README.md) / VFS 与实现

## `Vfs` trait 与全局挂载

- `Vfs: Send + Sync`，全部方法接收 `&self`；具体实现通过内部锁保护可变状态。
- 方法集合：`exists`、`is_dir`、`metadata`、`read_file`、`create_file`、`mkdir`、`unlink`（返回移交的 `Option<(Vec<u8>, FileMeta)>`）、`rename`、`remove_dir`、`write_at`、`truncate`、`set_times`、`read_at`、`list_dir`、`create_pipe`、`pipe_write`、`pipe_read`、`pipe_poll`。
- 默认实现：`truncate`、`set_times`、`rename`、`remove_dir` 返回 `false`；`RootFs` 按路径路由并覆盖需要的行为。
- 全局对象：

```rust
static VFS: spin::Once<Box<dyn Vfs>> = spin::Once::new(); // 私有
pub fn install(vfs: Box<dyn Vfs>);
pub fn with_vfs<R>(f: impl FnOnce(&dyn Vfs) -> R) -> Option<R>;
```

- `install(vfs)` 通过 `VFS.call_once` 安装一次；重复安装忽略后续对象。当前仅 `fs::init` 经 `RootFs::install_from_ext4` 调用。
- `with_vfs(f)` 只读读取一次性全局对象；未安装返回 `None`；不持有全局锁，由被调用的 `RootFs` 组件锁保护状态。
- `normalize(cwd, path)` 为纯词法规范化：预分配 `cwd.len() + path.len() + 1` 容量并单次构造结果；非绝对路径从 `cwd` 分段；忽略空段与 `.`；`..` 弹出末尾分量；根为 `/`，不解析符号链接、不访问 VFS。

接口签名见 [kernel/fs/vfs.md](../../interface/kernel/fs/vfs.md)。

## `RootFs`

`RootFs` 是唯一安装的 `Vfs` 实现，持有：

```rust
pub struct RootFs {
    root: Mutex<Ext4Overlay>,
    procfs: Mutex<ProcFs>,
    devfs: Mutex<DevFs>,
    shm: Mutex<MemVfs>,
}
```

路由：

| 路径 | 组件 | 说明 |
| --- | --- | --- |
| `/` | `root` + 列表追加 | `exists`/`is_dir` 直接为真；列表由 `Ext4Overlay` 提供并追加 `proc`、`dev` |
| `/proc` 及其子路径 | `ProcFs` | 独立 `Mutex<ProcFs>` |
| `/dev/shm` 及其子路径 | `MemVfs` | `RootFs::shm_path` 映射到内存文件系统根 `/shm` |
| `/dev` 及其他设备路径 | `DevFs` | 独立 `Mutex<DevFs>` |
| 其他路径 | `Ext4Overlay` | 独立 `Mutex<Ext4Overlay>`，叠加只读 EXT4 与可写内存 overlay |

- 读路径只取非可变 guard；写路径在匹配组件上取可变 guard，仅修改一个组件。
- 管道 id 统一由 `root` 组件的 `MemVfs` 管理；`ProcFs`/`DevFs` 不提供管道实现。
- `RootFs` 的目录列表在根路径追加 `proc` 与 `dev`，保证 `/proc` 与 `/dev` 可见。
- 挂载初始化见 [fs::init](README.md) 与 [启动流程](../boot.md)。

## `Ext4Overlay`

- 只读基础层：`ext4_view::Ext4`，以 `ostd::sync::SingleHart` 包装；由 `RootFs` 的 root 互斥锁串行访问。
- 可写层：`MemVfs` 内存树与 whiteout 集合；新文件/目录修改保留在内存 overlay，不回写块设备，重启即丢失。
- 首次写入/截断/重命名/更新时间基础文件时，从 EXT4 读入并物化到内存树。
- 缓存：
  - 基础路径映射与基础元数据缓存为互斥 `BTreeMap`，最多 4096 项；基础层只读无需失效。
  - `ext4-view` 块缓存约 1 MiB（4 KiB 块时 256 项）。
- 路径别名：
  - `/bin`、`/lib`、`/lib64`、`/usr/lib`、`/usr/lib64` 映射到 `/glibc` 或 `/musl` 套件目录。
  - 上述前缀下支持路径回退；`ld-musl-*` 在底层存在 `/musl/lib/libc.so` 时映射到该文件。
  - `/bin/*` 支持回退到套件 busybox。
- 元数据：
  - 基础路径合成 inode 为 FNV-1a 哈希低 31 位：`(hash & 0x7fff_ffff) | 1`（正整数）。
  - 基础层 `atime`/`mtime`/`ctime` 与 `ProcFs`/`DevFs` 时间戳为零值。
- 路径解析：`Ext4Overlay` 与 `MemVfs` 的 `resolve_path` 返回 `Cow<str>`，已规范化路径直接借用、不分配，否则调用一次 `normalize` 返回 owned `String`；`MemVfs` 不保存符号链接目标，路径解析不跟随符号链接。
- 读取实现：
  - `VirtioReader` 将 `crate::driver::VirtioBlk` 适配为 `ext4_view::Ext4Read`。
  - 对齐扇区直接调用 16 KiB virtio-blk 读，避免 4 KiB 栈中转与多请求拆分；非对齐头尾使用 512 字节栈缓冲。

## `MemVfs`

- 使用 `BTreeMap<String, VNode>` 保存目录/文件内容、inode、权限与 `atime`/`mtime`/`ctime`。
- `resolve_path(path)` 对已规范化路径返回 `Cow::Borrowed`，否则单次 `normalize` 返回 `Cow::Owned`；节点不保存符号链接目标。
- 支持创建、按偏移写入扩展、`truncate`（按新长度补零或截断，刷新 `mtime`/`ctime`）、重命名（含子树）、删除、`set_times`（任一 `Some` 时更新 `ctime`）与管道队列（`VecDeque<u8>`）。
- 根与新建节点使用 `TimeSpec::now()`。
- 管道容量 16 KiB；读写等待语义见 [task/io.md](../task/io.md)。
- 未实现块粒度磁盘同步与真实 inode 分配策略。

## `ProcFs`

提供：

- `/proc/mounts`、`/proc/meminfo`、`/proc/uptime`。
- `/proc/<pid>/{stat,status,cmdline}`；`/proc/self` 指向当前 pid。
- `/proc` 列出进程目录。

`ProcFs` 在持有 procfs 组件锁时读取任务表，形成 `ProcFs -> TASK_MANAGER` 顺序；不获取 `SharedSpace` 锁。接口见 [fs_impls.md](../../interface/kernel/fs/fs_impls.md)。

## `DevFs`

提供固定设备表与最小设备语义：

| 路径 | 语义 |
| --- | --- |
| `/dev/null`、`/dev/tty`、`/dev/console`、`/dev/cpu_dma_latency` | 写入丢弃，读返回 0 |
| `/dev/zero` | 读填充 0 |
| `/dev/random`、`/dev/urandom` | 以时间与原子计数器混合的 xorshift 伪随机字节填充读取缓冲；非阻塞、非密码学安全熵源 |
| `/dev/rtc`、`/dev/rtc0`、`/dev/misc/rtc` | RTC 通过 `ioctl(RTC_RD_TIME)` 读取 HAL 当前时间换算的 `rtc_time` 结构 |
| `/dev`、`/dev/misc` | 目录 |

- 设备路径的 `fstat`/`stat` 报告对应字符设备 `rdev` 主次设备号。
- `/dev/shm` 由 `RootFs` 映射到独立 `MemVfs`（根路径 `/shm`），不与 SysV 共享内存段表混用。

## 挂载与兼容语义

- `fs::init()`：探测 virtio-blk、只读挂载 EXT4、调用 `install_from_ext4` 安装 `RootFs`、创建 `/tmp`，并在 `/init` 不存在时写入 `kernel/build.rs` 嵌入的 freestanding `/init`。
- `task::run_init()` 启动 `/init` 前再次确保 `/tmp` 存在。
- `mount`/`umount2` 只验证挂载点目录存在并返回成功，不建立真实挂载表。
- `statfs`/`fstatfs` 返回固定的 ext4 魔数 `0xef53` 与块大小等字段。
- `ioctl` 除 RTC 读取外返回 `ENOTTY`。
- 文件系统写入不持久化；`fsync`/`fdatasync` 不执行写回。

## 相关接口

- [kernel/fs/vfs.md](../../interface/kernel/fs/vfs.md)
- [kernel/fs/fs_impls.md](../../interface/kernel/fs/fs_impls.md)
- [kernel/fs/mod.md](../../interface/kernel/fs/mod.md)
- [kernel/fs/ext4.md](../../interface/kernel/fs/ext4.md)
- [存储层](storage.md)
- [已知限制](../limits.md)
