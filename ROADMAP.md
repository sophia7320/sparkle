# sparkle 路线图

## 当前阶段：官方测试流程与 `basic`/`busybox`/`lua` 测试组

目标：在 riscv64 与 loongarch64 的评测 QEMU 环境中，内核挂载 EXT4 测试磁盘，由内嵌 `/init` 发现并串行执行测试组（`basic`、`busybox`、`lua` 等），按官方格式输出结果并主动关机。

### 完成标准

- 在评测 QEMU 参数（`-smp`、`-m`、`-drive`、`-icount` 等）下启动。
- 挂载 EXT4 测试磁盘并通过 VFS 读取测试目录与脚本。
- 按顺序输出 `#### OS COMP TEST GROUP START <group> ####`、`Testing <name> :` 与 `#### OS COMP TEST GROUP END <group> ####`。
- 每个测例在用户态执行、等待并回收，全部组完成后主动关机，QEMU 正常退出。
- riscv64 与 loongarch64 均通过。

### 子里程碑

- [x] B0 存储与文件系统：virtio-blk（rv MMIO / la PCI）、EXT4 只读解析、目录遍历，能定位磁盘根目录的 `basic/`。
- [x] B1 用户态执行：双架构用户页表（Sv39 / 四级页表）、ELF64 加载（`ET_EXEC`/`ET_DYN`、`PT_INTERP`）、U/S 切换、trap、系统调用与内嵌 `/init` 启动。
- [x] B2 进程与内存：`clone`/`fork`/共享地址空间线程、`execve`、`wait4`（含 `WNOHANG`）、协作调度器、`brk`、`mmap`、`munmap`、`mprotect`、COW。
- [x] B3 VFS 与管道：`open`、`openat`、`read`、`write`、`close`、`dup`、`dup2`、`pipe`、`socketpair`、`fstat`、`getcwd`、`chdir`、`getdents64`、`mkdirat`、`unlinkat`、`renameat`、`statfs` 等，可写内存 overlay、`mount`/`umount2`（目录校验）。
- [x] B4 时间与系统信息：`uname`、`gettimeofday`、`clock_gettime`、`nanosleep`、`clock_nanosleep`、`times`、`yield`、`sysinfo`。
- [x] B5 测试驱动：内嵌 `/init` 发现并识别 `*_testcode.sh` 测试组，按脚本或 `run-all.sh`/目录扫描驱动测例，输出组起止标记与 `Testing <name> :`，完成后关机。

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
3. 持久化文件系统写入、多核调度等能力扩展（当前限制见 `doc/architecture.md`）

## 实现约束

- 评测工具链为 `nightly-2025-01-18`（rustc 1.86），`make all` 生成 `kernel-rv` 与 `kernel-la`。
- 构建离线、不依赖隐藏目录、不提交第三方二进制文件。
- 具体实现方案在各里程碑讨论确定后补充。
