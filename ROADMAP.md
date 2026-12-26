# sparkle 路线图

## 当前阶段：官方测试流程与 `basic`/`busybox`/`lua`/`libcbench`/`iperf` 测试组

目标：在 riscv64 与 loongarch64 的评测 QEMU 环境中，内核挂载 EXT4 测试磁盘，由内嵌 `/init` 发现并串行执行测试组（`basic`、`busybox`、`lua`、`libcbench`、`iperf` 等），按官方格式输出结果并主动关机。当前 `iperf` 测例 6/6 通过，`libcbench` 测例通过。

### 完成标准

- 在评测 QEMU 参数（`-smp`、`-m`、`-drive`、`-icount` 等）下启动。
- 挂载 EXT4 测试磁盘并通过 VFS 读取测试目录与脚本。
- 按顺序输出 `#### OS COMP TEST GROUP START <group> ####`、`Testing <name> :` 与 `#### OS COMP TEST GROUP END <group> ####`。
- 每个测例在用户态执行、等待并回收，全部组完成后主动关机，QEMU 正常退出。
- riscv64 与 loongarch64 均通过。

### 子里程碑

- [x] B0 存储与文件系统：virtio-blk（rv MMIO / la PCI）、EXT4 只读解析、目录遍历，能定位磁盘根目录的 `basic/`。
- [x] B1 用户态执行：双架构用户页表（Sv39 / 四级页表）、ELF64 加载（`ET_EXEC`/`ET_DYN`、`PT_INTERP`）、U/S 切换、trap、系统调用与内嵌 `/init` 启动。
- [x] B2 进程与内存：`clone`/`fork`/共享地址空间线程、线程退出与回收生命周期、`execve`、`wait4`（含 `WNOHANG`）、协作调度器、`brk`、需求分页匿名 `mmap`（`MmState` 匿名 VMA 与驻留页）、`munmap`、`mprotect`、COW 与只读保护。
- [x] B3 VFS 与管道：`open`、`openat`、`read`、`write`、`close`、`dup`、`dup2`、`pipe`、`socketpair`、`fstat`、`getcwd`、`chdir`、`getdents64`、`mkdirat`、`unlinkat`、`renameat`、`statfs`、`truncate`/`ftruncate`、`pread64`/`pwrite64`、`fsync`/`fdatasync` 等，可写内存 overlay（含 `/usr/lib`/`/usr/lib64` 映射）、`/tmp`、`O_TRUNC`/`O_TMPFILE`、`/dev/urandom`、`mount`/`umount2`（目录校验；未链接路径的 `ftruncate`/`mmap` 为兼容捷径）。
- [x] B4 时间与系统信息：`uname`、`gettimeofday`、`clock_gettime`、`nanosleep`、`clock_nanosleep`、`times`、`yield`、`sysinfo`、`getrusage`。
- [x] B5 测试驱动与自测：内嵌 `/init` 发现并识别 `*_testcode.sh` 测试组，按脚本或 `run-all.sh`/目录扫描驱动测例，输出组起止标记与 `Testing <name> :`，完成后关机；测试内核运行页分配器自测、frame-lock/COW 回归测试、block 与 EXT4 smoke 测试。
- [x] B6 网络与运行时兼容：loopback IPv4/IPv6 TCP/UDP socket 栈及 `pselect6` 等系统调用覆盖 `iperf` 6/6，需求分页与线程生命周期实现支持 `libcbench`，`virtio-net` 仅实现设备探测、特性协商、队列配置与 MAC 读取基础（未接入网络栈）。

### basic 测例清单

| 子系统 | 测例 |
| --- | --- |
| 进程/调度 | `fork` `clone` `execve` `exit` `wait` `waitpid` `yield` `sleep` `getpid` `getppid` |
| 内存 | `brk` `mmap` `munmap` |
| 文件/VFS | `open` `openat` `read` `write` `close` `dup` `dup2` `pipe` `fstat` `getcwd` `chdir` `getdents` `mkdir_` `unlink` `mount` `umount` |
| 系统信息/时间 | `uname` `gettimeofday` `times` |

测例二进制来自 pre-2025 测试仓库 `basic/user`：既有 freestanding 静态 ELF（`-nostdlib`，入口 `0x1000`，直接发起 syscall），也有依赖套件 `lib` 的动态 ELF；内核 ELF 加载器支持 `ET_EXEC`、`ET_DYN` 与 `PT_INTERP`。

### 后续阶段

1. `libc-test`（动态链接与 libc 兼容）
2. 其余官方测试集
3. inode 引用与真实文件描述符语义（移除未链接文件的 `ftruncate`/`mmap` 兼容捷径），`virtio-net` 收发接入真实网络栈
4. 持久化文件系统写入、多核调度等能力扩展（当前限制见 `doc/architecture.md`）

## 实现约束

- 评测工具链为 `nightly-2025-01-18`（rustc 1.86），`make all` 生成 `kernel-rv` 与 `kernel-la`。
- 构建离线、不依赖隐藏目录、不提交第三方二进制文件。
- 具体实现方案在各里程碑讨论确定后补充。
