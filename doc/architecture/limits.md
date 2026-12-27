# 已知限制与兼容占位

[架构总览](README.md) / 已知限制

本文按子系统汇总当前实现的明确边界。各主题页中的“已知边界”与本文保持同一事实源；接口文档描述具体错误码与调用约束。

## 平台与调度

- 单 hart 运行，无 SMP 与内核抢占；官方 QEMU 命令默认 `-smp 1`。
- supervisor timer 抢占只作用于用户态任务；无就绪任务但有截止时间时以 `busy_wait_ms` 忙等至最近截止时间。
- 无多核调度、CPU 亲和性真实控制；调度设置类系统调用不改变运行队列行为。
- 进程凭证与权限检查为兼容占位：所有进程视为 uid/gid 0；`setsid` 返回当前 pid；`getrusage` 清零；`prlimit64` 维护 16 项表但仅 `RLIMIT_NOFILE` 约束 fd 分配。
- `exit_group` 与单任务 `exit` 共用路径，不终止同线程组其他线程；仅线程组致命信号/`SIGKILL` 通过 `force_kill_locked` 终止线程组。
- 主线不携带形式化验证规格或产物；形式化验证在独立实验分支以主线代码为对象维护。

## 信号、定时与等待

- 每信号仅 1 个 pending 位，无排队；`rt_sigtimedwait` 复用单 pending 位与最近一次 `si_code`/`si_pid`。
- 无 `sigaltstack` 系统调用（altstack 由继承/`rt_sigreturn` 恢复）、无 `SA_RESTART`、无 `sigwaitinfo`、无作业停止/继续控制；`SIGSTOP` 无独立停止语义。
- `SIGCHLD` 仅在父进程安装非默认/非忽略处理函数或等待 `rt_sigtimedwait` 时通知。
- robust list 最多遍历 128 项，仅处理匹配当前 tid 的 futex 并置 `FUTEX_OWNER_DIED`。
- futex 仅实现 `WAIT/WAKE/WAIT_BITSET/WAKE_BITSET/REQUEUE/CMP_REQUEUE` 的最小语义；无优先级继承、bitset 掩码精确匹配等完整语义。
- 仅支持 `ITIMER_REAL`；无 `ITIMER_VIRTUAL`/`ITIMER_PROF`，无独立 `alarm` 系统调用。
- `mlock`/`munlock`/`munlockall` 恒成功；`mlockall`/`mlock2` 仅校验 flags。

## 内存与虚存

- 匿名 `mmap` 采用需求分页；文件映射在建立时急切读入并复制全部内容（包括解除链接快照）。
- 单次分配受 `MAX_SINGLE_ALLOC_BYTES`（固定 20 MiB）与 `USER_VA_LIMIT`、内核 identity 区间限制。
- 不支持文件 `MAP_SHARED` 写回、交换、按需文件缺页或 `mremap`。
- `brk` 缩小时不解除已映射页；低于 `brk_start` 的请求被钳制回当前 `brk`。
- 页面权限、COW、`shared` 与 dirty 状态以叶 PTE 元数据为唯一硬件依据；`MmState` 仅记录匿名/共享范围、驻留页与 `shm_regions`。
- SysV 共享内存仅实现最小子集（`shmget`、`shmctl` 仅 `IPC_RMID`、`shmat`、`shmdt`）：
  - 不支持 `IPC_STAT`/`IPC_SET`/`IPC_INFO`。
  - 无权限/uid/gid/mode 检查，忽略 `IPC_EXCL` 等标志。
  - 无 attach 计数或最后解除自动回收；`shmdt` 不影响段表与其他挂接。
  - `shmat` 急切映射全部零页帧（非需求分页）；`/dev/shm` 为独立 `MemVfs`，与 SysV 段表分离。
- 解除链接文件采用路径键控的内存快照（`DetachedFile`），不是真实 inode 引用：无硬链接/nlink 共享，数据由 VFS 节点按值移交，新打开无法按路径访问。

## 文件系统与存储

- 文件写入只保存在内存 overlay，不回写块设备；重启丢失；`fsync`/`fdatasync`/`msync` 不执行持久化。
- `mount`/`umount2` 不维护挂载表，仅验证挂载点目录存在；`statfs`/`fstatfs` 返回固定字段。
- `/dev/urandom` 为基于时间与计数器的 xorshift 伪随机源，非密码学安全熵源。
- `readlinkat` 对缺失路径返回 `ENOENT`、对现有路径返回 `EINVAL`；`ioctl` 除 RTC 读取外返回 `ENOTTY`。
- `/dev` 为固定设备表与最小设备语义，无真实字符设备驱动；`ProcFs` 仅提供 mounts/meminfo/uptime 与进程 stat/status/cmdline。
- 块层不提供写入回写文件系统的持久化语义；`virtio-net` 仅完成设备探测、特性协商、收发队列配置与 MAC 读取，未实现包收发。
- `MemVfs` 未实现块粒度磁盘同步与真实 inode 分配策略；管道容量固定 16 KiB。

## 网络

- 仅进程内 loopback IPv4/IPv6 TCP/UDP；不支持 ICMP、raw socket、真实路由或网卡收发。
- socket 选项为常见子集；无 `epoll`。
- `pselect6`/`ppoll` 忽略 sigmask 与 except 集合；普通文件与标准输入输出按请求事件视为就绪；管道/socketpair/socket 按真实队列/连接状态就绪。
- `virtio-net` 尚未接入内核网络栈。

## 进程、ELF 与 ABI

- ELF 加载采用固定装载基址：主程序 `0x0010_0000`，解释器 `0x2000_0000`；仅支持单个 `PT_INTERP` 解释器。
- 路径/字符串上限 256 字节；`argv`/`envp` 最多 255 项（`read_user_string_array` 最多 256 个指针）。
- `wait4` 状态仅写 `exit_code << 8` 四字节；信号终止编码为 `128 + signo`。
- `clone` 未实现 `CLONE_FS`/`CLONE_SIGHAND`；`execve` 支持最多 4 层 shebang。
- host 目标仅为编译期桩实现，不用于运行。

## 测试基线

- `glibc libctest` 在两架构保留 36 个基线/环境失败，使 `official-full-run` 的日志失败检测返回非零，但 guest 自然关机状态为 0。
- `loongarch64 musl cyclictest` 因 rootfs musl libc 的调度参数系统调用返回 `-ENOSYS` 产生调度参数错误，但进程自然完成。
- `ltp` 默认不进入常规全量镜像（`OFFICIAL_FULL_EXCLUDE=ltp`）。
- 详见 [testing.md](testing.md)。
