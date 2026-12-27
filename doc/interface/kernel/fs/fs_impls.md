# `kernel::fs::fs_impls`

源文件：`fs/fs_impls/{mod,root,overlay,mem,procfs,devfs}.rs`。`fs_impls` 公开 `root`、`overlay`、`mem`、`procfs`、`devfs` 五个模块；`RootFs` 实现 `crate::fs::vfs::Vfs`，各组件以固有方法提供具体文件系统操作并封装私有状态。所有内部字段均为私有；`RootFs` 将 `root`、`procfs`、`devfs`、`shm` 分别放入独立 `Mutex`，按路径路由后只锁对应组件，组件内部缓存与 ext4 访问另有自己的锁，不存在全局 VFS 互斥锁。

## `RootFs`（`root.rs`）

```rust
pub struct RootFs {
    root: Mutex<Ext4Overlay>,
    procfs: Mutex<ProcFs>,
    devfs: Mutex<DevFs>,
    shm: Mutex<MemVfs>,
}
impl RootFs {
    pub fn new(root: Ext4Overlay) -> Self;
}
pub fn install_from_ext4(ext4: ext4_view::Ext4);
```

- 私有 `enum Route { Proc, Dev, Shm, Root }` 与 `fn route(path: &str) -> Route`：`path == "/proc"` 或 `path.starts_with("/proc/")` → `Proc`；`path == "/dev/shm"` 或 `path.starts_with("/dev/shm/")` → `Shm`；`path == "/dev"` 或 `path.starts_with("/dev/")` → `Dev`；否则 `Root`。
- `RootFs::new` 以传入 `Ext4Overlay` 构造，内部创建无状态 `ProcFs`、`DevFs` 与独立 `shm: MemVfs::new()` 并调用 `shm.mkdir("/shm")`。
- `install_from_ext4(ext4)`：`install(Box::new(RootFs::new(Ext4Overlay::new(ext4))))` 安装为全局 VFS。
- 私有 `root_path(&self, path) -> String`：委托 `self.root.resolve_path(path)`（经 `MemVfs` 的符号链接解析）；私有 `shm_path(path)` 将 `/dev/shm` 映射为 `/shm`，`/dev/shm/<rest>` 映射为 `/shm/<rest>`。
- `Vfs for RootFs`：
  - `exists`: `"/"` 恒真；路由后分别委托 `procfs`/`devfs`/`shm`（`shm_path`）/`root`（`root_path`）。
  - `is_dir`: `"/"` 恒真；按路由委托（`Shm` 使用 `shm_path`，Root 使用 `root_path`）。
  - `metadata`/`read_file`: 按路由委托（`Shm` 使用 `shm_path`，Root 使用 `root_path`）。
  - `create_file`/`mkdir`: `Proc`/`Dev` 返回 `false`；`Shm` 委托 `shm`（`shm_path`）；`Root` 委托 `root`（`root_path`）。
  - `unlink`/`remove_dir`: `unlink` 在 `Proc`/`Dev` 返回 `None`，否则委托 `shm.unlink`（`shm_path`）或 `root.unlink`（参数为 `root.resolve_parent_path(path)`）；`remove_dir` 在 `Proc`/`Dev` 返回 `false`，否则委托 `shm`/`root`。
  - `rename`: 若 old/new 路由为 `Proc`/`Dev` 返回 `false`；若任一为 `Shm` 则仅当两者均为 `Shm` 时委托 `shm.rename(shm_path(old), shm_path(new))`，跨路由返回 `false`；否则对两路径分别 `root.resolve_parent_path` 后委托 `root.rename`。
  - `write_at`: 按路由委托（`Shm` 使用 `shm_path`，Root 使用 `root_path`）。
  - `truncate`: `Proc` 返回 `false`；`Dev` 委托 `devfs`；`Shm` 委托 `shm`（`shm_path`）；`Root` 委托 `root`（`root_path`）。
  - `set_times`: `Shm` 委托 `shm.set_times`（`shm_path`）；`Root` 委托 `root.set_times`（`root_path`）；`Proc`/`Dev` 返回 `false`。
  - `read_at`: 按路由委托（`Shm` 使用 `shm_path`，Root 使用 `root_path`）。
  - `list_dir`: `"/"` 时取 `root.list_dir("/")`，若不存在名为 `proc`/`dev` 的条目则追加 `("proc",true)`/`("dev",true)`；其他按路由委托（Root 使用 `root_path`）。
  - `create_pipe`/`pipe_write`/`pipe_read`/`pipe_poll`: 全部委托 `self.root`（最终到 `MemVfs`）。

## `Ext4Overlay`（`overlay.rs`）

```rust
pub struct Ext4Overlay {
    ext4: SingleHart<ext4_view::Ext4>, // 只读底层，经 SingleHart 包装；由 RootFs root 组件 Mutex 串行访问
    mem: MemVfs,                       // 可写覆盖层（节点、管道、whiteout 由外层维护）
    whiteouts: BTreeSet<String>,       // 已删除底层路径集合
    map_cache: Mutex<BTreeMap<String, String>>,
    meta_cache: Mutex<BTreeMap<String, Option<FileMeta>>>,
}
impl Ext4Overlay {
    pub fn new(ext4: ext4_view::Ext4) -> Self;
    pub(crate) fn resolve_path(&self, path: &str) -> String;
    pub(crate) fn resolve_parent_path(&self, path: &str) -> String;
}
```

私有辅助：

- `fn path_inode(path: &str) -> u64`：FNV-1a 64 位哈希（offset `0xcbf2_9ce4_8422_2325`，prime `0x0100_0000_01b3`），取低 31 位 `(hash & 0x7fff_ffff) | 1`（正整数合成 inode）；用于底层路径的合成 inode。
- `fn base_meta(path: &str, meta: &ext4_view::Metadata) -> FileMeta`：类型位目录 `0o040000`、符号链接 `0o120000`、其他 `0o100000`，权限位取 `meta.mode()`；`size = meta.len()`，`inode = path_inode(path)`，`nlink = 1`；`atime`/`mtime`/`ctime` 均为 `TimeSpec::default()` 零值（读基础层不暴露 ext4 时间戳）。
- `Ext4Overlay` 有不可变的只读基础层缓存：`map_cache: Mutex<BTreeMap<String, String>>` 缓存基础路径映射，`meta_cache: Mutex<BTreeMap<String, Option<FileMeta>>>` 缓存按原始路径生成的元数据；两者最多 4096 项，基础 EXT4 只读因此无需失效；`base_meta_direct` 直接查询底层元数据，覆盖层新建/删除仍先检查 `mem`/`whiteouts`。
- `map_base_path(&self, path: &str) -> String`：查 `map_cache`，未命中调用 `map_base_path_uncached` 并写回；底层路径存在（含目录）时原样返回；否则兼容发布镜像布局映射：
  - `/bin` → 存在的 `/glibc` 或 `/musl` 目录；
  - `/lib`、`/lib64`、`/usr/lib`、`/usr/lib64` → 存在的 `/glibc/lib` 或 `/musl/lib` 目录；
  - `/lib/<rest>`、`/lib64/<rest>`、`/usr/lib/<rest>`、`/usr/lib64/<rest>` → 若 `rest` 以 `ld-musl-` 开头且底层存在 `/musl/lib/libc.so` 则直接映射到 `/musl/lib/libc.so`；否则依次检查存在的 `/glibc/lib/<rest>`、`/musl/lib/<rest>`；
  - `/bin/<rest>` → 存在的 `/glibc/busybox` 或 `/musl/busybox`；
  - 其他返回原路径。
- `base_exists`/`base_is_dir`：经 `base_meta_cached` 查询只读基础层元数据缓存；`combined_is_dir`：whiteout 为假；覆盖层存在则取 `mem.is_dir`；否则 `base_is_dir`。
- `ensure_parent_dirs(&mut self, path) -> bool`：逐级遍历父目录：覆盖层存在时要求为目录；whiteout 返回 false；底层为目录时在覆盖层 `mem.mkdir` 物化；否则返回 false；根目录直接 true。
- `base_list_dir(&self, path) -> Option<Vec<(String,bool)>>`：映射后调用 `ext4.read_dir`，过滤 `.`/`..`，返回 `(name, file_type.is_dir())`；任一目录项读取失败返回 `None`。
- `materialize_base_file(&mut self, path) -> bool`：覆盖层已有则返回其非目录；否则读取映射后的底层文件内容（失败 false），确保父目录存在，在覆盖层创建文件并 `write_at(0, &data)` 写入全部字节。

`Ext4Overlay` 固有方法语义（由 `RootFs` root 组件 `Mutex` 保护）：

- `exists`: whiteout 为 false；覆盖层存在为 true；否则 `base_exists`。
- `is_dir`: `combined_is_dir`。
- `metadata`: whiteout `None`；覆盖层存在返回 `mem.metadata`；否则返回 `base_meta_cached(path)`（inode 使用未映射的原始 `path` 哈希，结果缓存）。
- `read_file`: whiteout `None`；覆盖层存在返回 `mem.read_file`；否则底层 `ext4.read(mapped)`。
- `create_file`: 已存在时返回 `!is_dir`（目录返回 false）；否则 `ensure_parent_dirs` 后 `mem.create_file`。
- `mkdir`: 已存在返回 false；否则 `ensure_parent_dirs` 后 `mem.mkdir`。
- `unlink`: `base = base_exists(path)`；覆盖层存在时要求非目录并取得 `mem.unlink` 移交的数据，否则若 `!base` 返回 `None`；覆盖层不存在且底层存在时读取映射后底层文件内容与当前元数据形成 `(data, meta)`；若 `base` 则插入 whiteout；返回 `Some((data, meta))`。删除覆盖层下的目录返回 `None`。
- `remove_dir`: 根 `/` 返回 false；`base` 与覆盖层均不存在返回 false；要求 `combined_is_dir` 且 `list_dir(path)` 为 `Some(空列表)`（合并后无条目）；若覆盖层存在则 `mem.remove_dir` 必须成功；若 `base` 插入 whiteout；返回 true。
- `rename`: `old == new` 返回 `exists(old)`；`exists(new) || !exists(old)` 返回 false；`ensure_parent_dirs(new)` 失败 false；若覆盖层存在 `old` 直接 `mem.rename(old,new)`；否则底层存在 `old` 时先 `materialize_base_file(old)` 再 `mem.rename`；成功后若 `old_base` 插入 whiteout(old)；返回 true。若 `old` 是底层目录，`materialize_base_file` 仅读取文件失败（目录不受支持）；覆盖层目录子树由 `mem.rename` 移动。
- `write_at`: whiteout 返回 `None`；覆盖层不存在时要求底层存在且非目录并 `materialize_base_file`；然后 `mem.write_at`。
- `truncate`: 不存在或为目录返回 false；覆盖层不存在时先 `materialize_base_file`；然后 `mem.truncate`。
- `set_times(path, atime, mtime)`: whiteout 或不存在返回 false；覆盖层不存在时，底层路径为目录则 `ensure_parent_dirs` 后在覆盖层 `mkdir` 物化，否则 `materialize_base_file` 物化；随后委托 `mem.set_times(path, atime, mtime)`（更新 `atime`/`mtime` 中提供的值并在任一 `Some` 时更新 `ctime`）。
- `read_at`: whiteout 返回 `Some(0)`；覆盖层存在返回 `mem.read_at`；否则底层 `open(mapped)`、`seek_to(offset as u64)`、`read_bytes(out)`，出错返回 `None`。
- `list_dir`: 分别取得底层列表与覆盖层列表，两者均 `None` 返回 `None`；用 `BTreeMap<String,bool>` 合并，过滤 `join_path(path,name)` 命中的 whiteout；覆盖层条目覆盖同名底层条目；按键排序返回。
- 管道方法全部委托 `mem`。

## `MemVfs`（`mem.rs`）

```rust
pub struct MemVfs {
    nodes: BTreeMap<String, VNode>, // 路径 -> 节点
    pipes: BTreeMap<usize, Pipe>,   // 管道 id -> 环形缓冲
    next_pipe: usize,
    next_inode: u64,
}
impl MemVfs {
    pub(crate) fn new() -> Self;
    pub(crate) fn resolve_path(&self, path: &str) -> String;
    pub(crate) fn resolve_parent_path(&self, path: &str) -> String;
}
```

私有类型：

```rust
#[derive(Clone)]
struct VNode {
    is_dir: bool,
    data: Vec<u8>,
    inode: u64,
    mode: u32,
    nlink: u32,
    target: Option<String>, // 符号链接目标；当前无创建符号链接的公开 Vfs 方法，字段恒为 None
    atime: TimeSpec,
    mtime: TimeSpec,
    ctime: TimeSpec,
}
struct Pipe { data: VecDeque<u8> }
const PIPE_CAPACITY: usize = 16 * 1024; // 私有
```

- `new()`：取 `now = TimeSpec::now()`；插入根 `/`：`is_dir=true, inode=1, mode=0o040755, nlink=2, target=None, atime=mtime=ctime=now`；`pipes` 空；`next_pipe=1`；`next_inode=2`。
- `resolve_path(path)`：以 `normalize("/", path)` 开始，最多 8 轮迭代；按 `/` 分量解析，遇到节点 `target` 为 `Some` 时把目标（绝对或相对父目录）与剩余路径拼接、重新 `normalize("/", &full)` 后重新解析；8 轮后返回当前 `work`。`resolve_parent_path(path)`：`/` 返回 `/`；否则解析父路径后拼回请求文件名。
- 私有 `parent_is_dir(path)`：`/` 为真；否则父节点存在且 `is_dir`。
- `MemVfs` 固有方法（由 `RootFs` shm/root 组件 `Mutex` 保护）：
  - 文件创建：已存在则 `!is_dir`；父目录必须为目录；新节点 `mode=0o100644, nlink=1, inode=next_inode`；`next_inode` 递增；`atime`/`mtime`/`ctime` 初始化为 `TimeSpec::now()`。目录创建：不存在且父目录为目录；`mode=0o040755, nlink=1`，时间戳初始化为 `TimeSpec::now()`。
  - `unlink`: 仅非目录节点删除，移除节点并将其 `data: Vec<u8>` 与元数据按值移交为 `Some((data, FileMeta))`（不发生数据复制）；`remove_dir`: 拒绝 `/`、非目录、仍有任意键以 `path + "/"` 开头（子树非空）的情况。
  - `rename(old,new)`: `old==new` 返回是否存在；要求 `new` 父目录存在为目录且 `new` 不存在；移除 `old` 节点；把覆盖层中所有以 `old + "/"` 开头的键收集并移除，替换前缀为 `new + "/"` 后重新插入；最后插入 `new` 节点。子树节点被 `clone` 后移动（`VNode: Clone`）。
  - `write_at`: 非目录；`end = offset.checked_add(data.len())?`；超过现有长度时 `resize(end, 0)` 零填充；`data[offset..end].copy_from_slice(data)`；将 `mtime` 与 `ctime` 更新为 `TimeSpec::now()`；返回 `data.len()`。
  - `truncate`: 非目录节点 `data.resize(len, 0)`（扩展补零，缩短截断）；将 `mtime` 与 `ctime` 更新为 `TimeSpec::now()`；返回 true。
  - `set_times`: 路径不存在返回 false；更新 `atime`/`mtime` 中提供的值，若至少一个为 `Some` 则将 `ctime` 置为 `TimeSpec::now()`；返回 true。
  - `metadata`: 返回节点的 `inode`/`data.len()`/`mode`/`nlink` 与 `atime`/`mtime`/`ctime`。
  - `read_at`: 非目录且 `offset < data.len()` 时读 `min(available,out.len())` 字节；目录或偏移越界返回 `Some(0)`。
  - `list_dir`: 仅目录；枚举直接子项（`/` 下剥离前导 `/`；其他剥离 `path + "/"` 前缀），忽略含 `/` 的更深层键，返回 `(name, is_dir)`。
  - 管道：`create_pipe` 分配递增 id；`pipe_write` 写入 `min(PIPE_CAPACITY - len, data.len())` 字节并返回写入数（满时 0）；`pipe_read` 读取 `min(data.len(), out.len())` 字节并用 `zip` 逐字节写回；`pipe_poll` 返回 `readable = !data.is_empty()`、`writable = len < PIPE_CAPACITY`，id 不存在 `None`。

## `ProcFs`（`procfs.rs`）

```rust
pub struct ProcFs; // 单元结构体
```

固定内容常量（私有）：`MOUNTS` 为 `"/dev/root / ext4 rw 0 0\nproc /proc proc rw 0 0\ndevtmpfs /dev devtmpfs rw 0 0\n"`；`MEMINFO` 为固定文本（`MemTotal: 262144 kB`、`MemFree/MemAvailable: 131072 kB` 等）。私有函数：

- `uptime()`：读取 `crate::hal::current_time_ms() / 1000`，格式 `"{seconds}.00 {seconds}.00\n"`。
- `parse_pid(path)`：解析 `/proc/<pid|self>[/<file>]`，`self` 映射当前 pid（无当前进程则失败），最多一个文件分量，返回 `(pid, Option<file>)`。
- `content(path)`：`/proc/mounts`、`/proc/meminfo`、`/proc/uptime` 返回固定/动态内容；其他按 `parse_pid` 查找 `process_snapshot()` 中匹配 pid 并生成 `stat`/`status`/`cmdline`：`stat` 为 `"{pid} ({comm}) {state} {ppid} 0 ...\n"`（前四字段后固定零字段）；`status` 固定多行 `Name/State/Tgid/Pid/PPid/Uid/Gid/Threads/VmSize/VmRSS`；`cmdline` 为 `comm` 字节 + NUL。
- `is_pid_dir(path)`：`/proc/<pid>` 或 `/proc/self` 且进程存在（`process_exists`）；不含更深路径。
- `inode_for(path)`：固定 `/proc`=1、`/proc/mounts`=2、`/proc/meminfo`=3、`/proc/uptime`=4；进程文件 `0x10000 + pid * 8 + slot`（`stat=1`、`status=2`、`cmdline=3`，未知 0）。

`ProcFs` 固有方法（由 `RootFs` 的 procfs 组件 `Mutex` 保护）：

- `exists`: `/proc` 或固定文件、进程目录或 `content(path).is_some()`；`is_dir`: `/proc` 或 `is_pid_dir`。
- `metadata`: 目录返回 `mode=0o040555,nlink=2,size=0`；文件要求 `content` 成功，`mode=0o100444,nlink=1,size=数据长度`；inode 由 `inode_for` 计算；`atime`/`mtime`/`ctime` 均为 `TimeSpec::default()`。
- `read_file`: `content(path)`（每次重新生成，进程元数据为实时快照）。
- `write_at` 返回 `None`；`RootFs` 对 `ProcFs` 路由的 `create_file`/`mkdir`/`unlink`/`truncate`/`set_times`/`rename`/`remove_dir` 返回失败。
- `read_at`: 取 `content` 后私有 `slice_at(data, offset, out)`：偏移越界返回空（0），否则复制 `min(data.len()-offset,out.len())` 字节。
- `list_dir`: `/proc` 返回 `mounts`、`meminfo`、`uptime` 及所有 `process_snapshot()` 的 pid 目录项（按名称排序去重）；`/proc/<pid>` 若存在该进程且无文件分量则返回 `stat`、`status`、`cmdline`；其他 `None`。
- 锁：`ProcFs` 方法由 `RootFs` 的 procfs 组件 `Mutex` 保护，并在该锁内调用 `process_snapshot`/`process_exists`/`current_pid_value`，形成 `ProcFs -> TASK_MANAGER` 顺序；不获取 `SharedSpace` 锁。

## `DevFs`（`devfs.rs`）

```rust
pub struct DevFs; // 单元结构体
```

私有静态与常量：`URANDOM_COUNTER: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15)`；`DEV_DIRS = ["/dev", "/dev/misc"]`；`DEV_RTC_PATHS = ["/dev/misc/rtc", "/dev/rtc", "/dev/rtc0"]`；`is_device(path)` 匹配 `/dev/null`、`/dev/zero`、`/dev/random`、`/dev/urandom`、`/dev/tty`、`/dev/console`、`/dev/cpu_dma_latency` 或 RTC 路径；`inode_for` 固定分配 `0x20000..0x2000b`（`/dev`、`/dev/misc`、各设备，`/dev/cpu_dma_latency = 0x2000b`）；`fill_random(out)` 用当前时间微秒与 `URANDOM_COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15)` 混合得到种子（零则替换常量），按 8 字节块做 xorshift64（`<<13`, `>>7`, `<<17`）并以 `to_le_bytes()` 逐字节填充。

`DevFs` 固有方法（由 `RootFs` 的 devfs 组件 `Mutex` 保护）：

- `exists`: `DEV_DIRS` 或设备路径；`is_dir`: 仅 `DEV_DIRS`。
- `metadata`: 目录 `mode=0o040555,nlink=2,size=0`；设备 `mode=0o020666,nlink=1,size=0`（含字符/块设备类型位）；`atime`/`mtime`/`ctime` 均为 `TimeSpec::default()`。
- `read_file`: 设备路径返回 `Some(Vec::new())`，其他 `None`。
- `truncate`: `is_device(path)`；`RootFs` 对 `DevFs` 路由的 `create_file`/`mkdir`/`unlink`/`set_times`/`rename`/`remove_dir` 返回失败。
- `write_at`: 设备路径返回 `Some(data.len())`（丢弃数据），其他 `None`。
- `read_at`: `/dev/null`、`/dev/tty`、`/dev/console`、`/dev/cpu_dma_latency` 返回 `Some(0)`；`/dev/zero` 把 `out.fill(0)` 并返回 `Some(out.len())`；`/dev/random`、`/dev/urandom` 调用 `fill_random(out)` 并返回 `Some(out.len())`；RTC 路径返回 `Some(0)`；其他 `None`。
- `list_dir`: `/dev` 返回 `null/zero/random/urandom/tty/console/rtc/rtc0/cpu_dma_latency`（文件）与 `misc`、`shm`（目录）；`/dev/misc` 返回 `rtc`；其他 `None`。
