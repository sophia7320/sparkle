# sparkle 路线图

## 当前阶段：官方测试流程与全量并行验证

目标：在 riscv64 与 loongarch64 的评测 QEMU 环境中，内核挂载 EXT4 测试磁盘，由内嵌 `/init` 发现并执行测试组（`basic`、`busybox`、`lua`、`libcbench`、`iperf` 等），按官方格式输出结果并主动关机；`official-full-parallel` 按组隔离 root、镜像、日志与 hostfwd 端口并行运行全量测试集（非 glibc 套件的默认工作目录按 `-<suite>` 后缀隔离）。两架构单次启动全量 glibc 11 组均自然关机（`glibc libctest` 保留 36 个基线/环境失败）；riscv64 的 glibc 与 musl 全量组、loongarch64 的 glibc 全量组均自然退出；Stage 10 双架构 glibc 分组验证（`basic,busybox,lua,libcbench,lmbench,netperf,cyclictest`）自然关机通过；`iozone`/`unixbench` 在 `-icount` 下 guest 时间推进较慢，默认关闭外部 timeout 后可自然完成；loongarch64 静态 glibc 的 `fwscanf`/`fgetwc_buffering` 受上游 glibc 缺陷影响。

### 完成标准

- 在评测 QEMU 参数（`-smp`、`-m`、`-drive`、`-icount` 等）下启动。
- 挂载 EXT4 测试磁盘并通过 VFS 读取测试目录与脚本。
- 按顺序输出 `#### OS COMP TEST GROUP START <group> ####`、`Testing <name> :` 与 `#### OS COMP TEST GROUP END <group> ####`。
- 每个测例在用户态执行、等待并回收，全部组完成后主动关机，QEMU 正常退出；超时由宿主机 `timeout` 终止并与正常关机区分。
- 全量测试可通过 `official-full-parallel` 分组并行运行，每组拥有独立镜像、日志与端口，任一失败即汇总返回非零。
- riscv64 与 loongarch64 均通过。

### 子里程碑

- [x] B0 存储与文件系统：virtio-blk（rv MMIO / la PCI）、EXT4 只读解析、目录遍历，能定位磁盘根目录的 `basic/`。
- [x] B1 用户态执行：双架构用户页表（Sv39 / 四级页表）、ELF64 加载（`ET_EXEC`/`ET_DYN`、`PT_INTERP`）、U/S 切换、trap、系统调用与内嵌 `/init` 启动。
- [x] B2 进程与内存：`clone`/`fork`/共享地址空间线程、线程退出与回收生命周期、`execve`、`wait4`（含 `WNOHANG`）、调度器、`brk`、需求分页匿名 `mmap`（`MmState` 匿名 VMA 与驻留页）、`munmap`、`mprotect`、COW 与只读保护。
- [x] B3 VFS 与管道：`open`、`openat`、`read`、`write`、`close`、`dup`、`dup2`、`pipe`、`socketpair`、`fstat`、`getcwd`、`chdir`、`getdents64`、`mkdirat`、`unlinkat`、`renameat`、`statfs`、`truncate`/`ftruncate`、`pread64`/`pwrite64`、`fsync`/`fdatasync` 等，可写内存 overlay（含 `/usr/lib`/`/usr/lib64` 映射）、`/tmp`、`O_TRUNC`/`O_TMPFILE`、`/dev/urandom`、`mount`/`umount2`（目录校验）；解除链接文件通过打开描述符快照保留。
- [x] B4 时间与系统信息：`uname`、`gettimeofday`、`clock_gettime`、`nanosleep`、`clock_nanosleep`、`times`、`yield`、`sysinfo`、`getrusage`。
- [x] B5 测试驱动与自测：内嵌 `/init` 发现并识别 `*_testcode.sh` 测试组，按脚本或 `run-all.sh`/目录扫描驱动测例，输出组起止标记与 `Testing <name> :`，完成后关机；测试内核运行页分配器自测、frame-lock/COW 回归测试、block 与 EXT4 smoke 测试；提供 `official-test`/`official-full` 与 `official-full-parallel` 流程。
- [x] B6 网络与运行时兼容：loopback IPv4/IPv6 TCP/UDP socket 栈及 `pselect6`/`ppoll` 就绪等待覆盖 `iperf` 6/6，需求分页与线程生命周期实现支持 `libcbench`，`virtio-net` 仅实现设备探测、特性协商、队列配置与 MAC 读取基础（未接入网络栈）。
- [x] B7 信号、定时器与抢占：`SigAction`/屏蔽字/pending/altstack、`rt_sigaction`/`rt_sigprocmask`/`rt_sigreturn`、`rt_sigframe` 与固定 `rt_sigreturn` trampoline、`SIGSEGV`/`SIGCHLD`/`SIGALRM` 投递；`getitimer`/`setitimer` 的 `ITIMER_REAL`、supervisor timer 一次中断编程与用户态定时抢占、阻塞等待 `EINTR`。
- [x] B8 共享文件描述符与并行 runner：`FileDescription`/`FdTable`/`FileObject` 统一 fd 分派，`dup`/`dup3`/`fork` 共享描述与 `CLONE_FILES` 共享 fd 表，解除链接文件快照保留，`ppoll`/`pselect6` 泛化就绪；官方全量测试按组并行并隔离每组 root、镜像、日志与 hostfwd 端口（非 glibc 套件路径带 `-<suite>` 后缀）。
- [x] B9 兼容性补齐：rlimits/`prlimit64` 与 `RLIMIT_NOFILE` 约束 fd 分配、robust futex 退出处理、`rt_sigtimedwait`、线程组信号处置/致命信号终止、`FD_CLOEXEC`/`O_CLOEXEC`/`O_NONBLOCK`/`fcntl` FD/FL flags、`utimensat` 与时间戳、`readv`、`/dev/shm`、`/dev/cpu_dma_latency`、`ld-musl-*` 解释器映射、mmap/brk 边界与退出空间延迟释放；musl 测试镜像提取 glibc 库并支持按套件隔离并行日志。

### basic 测例清单

| 子系统 | 测例 |
| --- | --- |
| 进程/调度 | `fork` `clone` `execve` `exit` `wait` `waitpid` `yield` `sleep` `getpid` `getppid` |
| 内存 | `brk` `mmap` `munmap` |
| 文件/VFS | `open` `openat` `read` `write` `close` `dup` `dup2` `pipe` `fstat` `getcwd` `chdir` `getdents` `mkdir_` `unlink` `mount` `umount` |
| 系统信息/时间 | `uname` `gettimeofday` `times` |

测例二进制来自 pre-2025 测试仓库 `basic/user`：既有 freestanding 静态 ELF（`-nostdlib`，入口 `0x1000`，直接发起 syscall），也有依赖套件 `lib` 的动态 ELF；内核 ELF 加载器支持 `ET_EXEC`、`ET_DYN` 与 `PT_INTERP`。

### 当前测试缺口

- `libctest`：glibc 侧残留 36 个 locale/libgcc 等套件环境项；riscv64 musl libctest 217 项通过，loongarch64 musl `cyclictest` 因 rootfs musl libc 调度参数系统调用缺失报错但自然退出。
- `unixbench`：`-icount` 下 guest 时间推进缓慢，`iozone`/`unixbench` 位于组顺序后段；默认 `OFFICIAL_FULL_TIMEOUT=0` 由 guest 自然关机。
- loongarch64 静态 glibc `fwscanf`/`fgetwc_buffering`：上游 glibc 缺陷，非内核实现问题。
- 其余已知语义限制见 `doc/architecture/limits.md`（单 pending 信号、无 `sigaltstack`/`SA_RESTART`、`mlock*` 占位、解除链接快照非真实 inode 等）。

### 后续阶段

1. 收敛 `libctest` 的套件/环境相关项并继续验证长耗时组在单次启动流程下的稳定性，扩展其余官方测试集覆盖。
2. 真实 inode 引用与硬链接语义（替换解除链接文件的路径键控快照），`virtio-net` 收发接入真实网络栈。
3. 持久化文件系统写入、多核调度等能力扩展（当前限制见 `doc/architecture/limits.md`）。

## 实现约束

- 评测工具链为 `nightly-2025-01-18`（rustc 1.86），`make all` 生成 `kernel-rv` 与 `kernel-la`。
- 构建离线、不依赖隐藏目录、不提交第三方二进制文件。
- 具体实现方案在各里程碑讨论确定后补充。
