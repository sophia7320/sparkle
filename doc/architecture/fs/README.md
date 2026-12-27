# 文件系统与 VFS

[架构总览](../README.md) / 文件系统

## 组成

| 模块 | 职责 | 详细文档 |
| --- | --- | --- |
| `kernel/src/fs/vfs.rs` | `Vfs` trait、`TimeSpec`、`FileMeta`、`PipePoll`、`normalize`、一次性全局 VFS 挂载与无锁 `with_vfs` | [vfs.md](vfs.md) |
| `kernel/src/fs/fs_impls/` | `RootFs`、`Ext4Overlay`、`MemVfs`、`ProcFs`、`DevFs` | [vfs.md](vfs.md) |
| `kernel/src/fs/fd.rs` | `FileObject`、`FileDescription`、`FdTable`、打开描述注册表、`DetachedFile` 快照、fd 系统调用分派 | [fd.md](fd.md) |
| `kernel/src/fs/api.rs` | 文件路径、fd、`readv`/`writev`、fcntl flags、时间戳、poll/select 系统调用 | [fd.md](fd.md) |
| `kernel/src/fs/ext4.rs` | `VirtioBlk` 到 `ext4_view::Ext4Read` 的适配与只读挂载 | [storage.md](storage.md) |
| `kernel/src/fs/mod.rs` | 块设备探测、EXT4 挂载、安装 `RootFs`、创建 `/tmp`、写入内嵌 `/init` | [vfs.md](vfs.md) |

## 路径路由

```mermaid
flowchart LR
    path["规范化路径"] --> route{"RootFs::route"}
    route -- "/" --> root_list["Ext4Overlay 列表 + 追加 proc/dev"]
    route -- "/proc*" --> proc["ProcFs（独立 Mutex）"]
    route -- "/dev/shm*" --> shm["MemVfs（独立 root /shm）"]
    route -- "/dev*" --> dev["DevFs（独立 Mutex）"]
    route -- 其他 --> overlay["Ext4Overlay（独立 Mutex）"]
    overlay --> base["ext4_view::Ext4 只读基础层（SingleHart）"]
    overlay --> mem["可写 MemVfs 树 + whiteout"]
```

- 全局只安装一个 `RootFs`；`RootFs` 持 `root`、`procfs`、`devfs`、`shm` 四个独立 `Mutex`，路由后只锁匹配组件。
- 全局 VFS 对象采用一次性 `spin::Once<Box<dyn Vfs>>`；`with_vfs` 只读访问，不持有全局锁。
- 组件方法为固有方法并封装各组件状态；`Ext4Overlay` 内部路径/元数据缓存使用独立互斥锁，基础层 `ext4_view::Ext4` 通过 `SingleHart` 标记并由 `RootFs` 的 root 互斥锁串行访问。

## 锁顺序

- `FileDescription.inner -> RootFs 组件锁 -> TASK_MANAGER`：仅 `ProcFs` 读取任务表路径形成该链。
- 组件锁之间不嵌套；一次 VFS 操作只持有匹配路径的路由组件锁。
- `Ext4Overlay` 内部缓存锁属于 root 组件调用内部，路径映射/元数据缓存只读基础层，无失效逻辑。
- `FileDescription.inner -> DetachedFile`：脱链快照访问；`OPEN_DESCRIPTIONS` 锁不嵌套持有（先释放登记表锁再锁描述）。
- `fs::api` 的 `unlinkat`/`renameat` 先在 `with_vfs` 中完成 VFS 操作，释放组件锁后再调用 `fd::detach_path`/`fd::rename_path`。

## 相关接口

- [kernel/fs/mod.md](../../interface/kernel/fs/mod.md)
- [kernel/fs/vfs.md](../../interface/kernel/fs/vfs.md)
- [kernel/fs/fs_impls.md](../../interface/kernel/fs/fs_impls.md)
- [kernel/fs/fd.md](../../interface/kernel/fs/fd.md)
- [kernel/fs/ext4.md](../../interface/kernel/fs/ext4.md)
- [kernel/fs/api.md](../../interface/kernel/fs/api.md)
- [已知限制](../limits.md)
