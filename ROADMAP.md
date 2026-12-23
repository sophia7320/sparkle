# sparkle 路线图

## 当前阶段：初赛 `basic` 测试集

目标：在 riscv64 与 loongarch64 的评测 QEMU 环境中，内核扫描 EXT4 测试磁盘，运行 `basic` 测试集的 32 个测例，按官方格式输出结果并主动关机。

### 完成标准

- 在评测 QEMU 参数（`-smp`、`-m`、`-drive`、`-icount` 等）下启动。
- 输出 `#### OS COMP TEST GROUP START basic ####`。
- 依次运行 `basic/` 下的 32 个测例，输出 `Testing <name> :` 及测例结果。
- 输出 `#### OS COMP TEST GROUP END basic ####` 并主动关机，QEMU 正常退出。
- riscv64 与 loongarch64 均通过。

### 子里程碑

- [x] B0 存储与文件系统：virtio-blk（rv MMIO / la PCI）、EXT4 只读解析、目录遍历，能定位磁盘根目录的 `basic/`。
- [ ] B1 用户态执行：riscv64 垂直切片已完成（用户页表、ELF64 静态加载、U/S 切换、`write`/`exit`/`getpid`）；loongarch64 移植与完整 basic 驱动待完成。
- [ ] B2 进程与内存：`fork`、`clone`、`execve`、`wait`、`waitpid`、调度器、`brk`、`mmap`、`munmap`。
- [ ] B3 VFS 与管道：`open`、`openat`、`read`、`write`、`close`、`dup`、`dup2`、`pipe`、`fstat`、`getcwd`、`chdir`、`getdents`、`mkdir_`、`unlink`，可写文件系统、`mount`、`umount`。
- [ ] B4 时间与系统信息：`uname`、`gettimeofday`、`sleep`、`times`、`yield`。
- [ ] B5 测试驱动：扫描并识别 `basic_testcode.sh`，按规则直接驱动 basic 测例，输出组起止标记与 `Testing <name> :`，完成后关机。

### basic 测例清单

| 子系统 | 测例 |
| --- | --- |
| 进程/调度 | `fork` `clone` `execve` `exit` `wait` `waitpid` `yield` `sleep` `getpid` `getppid` |
| 内存 | `brk` `mmap` `munmap` |
| 文件/VFS | `open` `openat` `read` `write` `close` `dup` `dup2` `pipe` `fstat` `getcwd` `chdir` `getdents` `mkdir_` `unlink` `mount` `umount` |
| 系统信息/时间 | `uname` `gettimeofday` `times` |

测例二进制为 freestanding 静态 ELF（`-nostdlib`，入口 `0x1000`，直接发起 syscall），不依赖 libc 与动态链接器。

### 后续阶段

1. `busybox` 测试集（同时实现 busybox sh 与 applet 运行）
2. `lua`
3. `libc-test`（动态链接与 libc 兼容）
4. 其余测试集

## 实现约束

- 评测工具链为 `nightly-2025-01-18`（rustc 1.86），`make all` 生成 `kernel-rv` 与 `kernel-la`。
- 构建离线、不依赖隐藏目录、不提交第三方二进制文件。
- 具体实现方案在各里程碑讨论确定后补充。
