# 进程生命周期：clone、execve、ELF 与退出

[架构总览](../README.md) / [任务子系统](README.md) / 生命周期

## `clone` 与 `fork`

`clone` 按 Linux clone 标志处理，`fork`/`execve` 复用同一路径：

| 标志 | 行为 |
| --- | --- |
| `CLONE_VM` | 共享 `SharedSpace` 地址空间 |
| `CLONE_THREAD` | 共享 `tgid`，作为线程组成员 |
| `CLONE_FILES` | 共享同一张 `FdTable` |
| `CLONE_SETTLS` | 将 TLS 值写入子任务 trap frame 对应寄存器 |
| `CLONE_PARENT_SETTID` / `CLONE_CHILD_SETTID` / `CLONE_CHILD_CLEARTID` | 用户 tid 写入与退出清零 |
| `new_sp` | 设置子任务用户栈 |

- ABI 参数位置由 HAL 常量 `CLONE_TLS_ARG` / `CLONE_CHILD_TID_ARG` 决定，两架构不同。
- 未带 `CLONE_VM` 时，子进程通过 `AddressSpace::fork()` 获得 COW 地址空间。
- 未带 `CLONE_FILES` 时，子进程克隆 fd 槽位（含 `FD_CLOEXEC`）并共享底层 `FileDescription`（偏移与状态标志共享）。
- 子进程继承信号处置表、屏蔽字、altstack 与 rlimits；pending、`sig_codes`/`sig_pids`、sigwait、alarm 与 robust list 清零。
- `rt_sigaction` 对同 tgid 线程组广播处置。
- 未实现 `CLONE_FS`、`CLONE_SIGHAND` 与 `exit_group` 线程组退出；内部标志 `CLONE_REPLACE` 用于让 `execve` 复用 clone 路径。

## `execve`

- 读取并规范化路径，支持最多 4 层 `#!` shebang（解析解释器与可选参数并重写 argv）。
- 从 VFS 读取 ELF，在新 `AddressSpace` 中加载；准备 `argv/envp/auxv` 用户栈；重置用户寄存器/trap 上下文。
- 仅在新空间加载成功后替换当前 `space`，随后 `jump_to_user` 直接进入新程序入口；失败返回对应错误且不破坏旧地址空间。
- 成功时清空信号处置表、pending、`sig_codes`/`sig_pids`、altstack、robust list、sigwait 与 poll 等待状态；保留信号屏蔽字与 rlimits；按 `FD_CLOEXEC` 关闭 fd 槽，关闭事件在任务锁外唤醒。
- 使用传入 `envp`；为空时栈上提供默认 `PATH=/sbin:/usr/sbin:/bin:/usr/bin`；`ARCH_NAME` 经 auxv `AT_PLATFORM` 提供。
- `/proc/self/exe` 解析为当前 `exe_path`。

## ELF 加载器（`task/elf.rs`）

- 校验 ELF64 小端、`ELF_MACHINE`、`ET_EXEC`/`ET_DYN`。
- 映射 `PT_LOAD` 段：先以可写映射写入文件数据，再设置最终 `PF_R/W/X` 权限；处理 `PT_PHDR`/`PT_INTERP`。
- `ET_DYN` 使用固定装载基址：主程序 `0x0010_0000`，解释器 `0x2000_0000`。
- 只有一个 `PT_INTERP` 解释器时，将其 ELF 一并加载并把入口设为解释器入口；auxv 提供 `AT_PHDR/AT_PHENT/AT_PHNUM/AT_PAGESZ/AT_BASE/AT_ENTRY/AT_EXECFN` 等。
- 每个新地址空间在固定地址 `SIGRETURN_TRAMPOLINE_VA = 0x3f_ffff_f000` 映射只读可执行 trampoline 页（含 `rt_sigreturn` 指令序列）。
- 用户栈：`USER_STACK_TOP = 0x7fff_f000` 起 256 页（1 MiB）；初始帧包含 `argc/argv/envp/auxv`、传入 `envp` 或默认 `PATH=...`、`AT_RANDOM` 数据。
- 路径/字符串上限 256 字节；`read_user_string_array` 最多 256 个指针（255 项字符串）。
- 新地址空间装载使用不刷新 TLB 的映射/权限接口；激活时统一刷新，见 [地址空间](../memory/address_space.md)。

## 等待与退出

### `wait4`

- 支持指定 pid、`-1` 等待任意子进程、`WNOHANG`（`options & 1`）。
- 有僵尸子进程时回收，并向用户写 4 字节状态 `exit_code << 8`。
- 无子进程返回 `ECHILD`；无就绪子进程且未设 `WNOHANG` 时进入 `WaitingChild`，可被信号打断返回 `EINTR`，子进程退出时唤醒并写状态。
- 线程退出时立即从任务表移除，不作为 `wait4` 的僵尸子进程。
- 信号终止编码为 `128 + signo`（`sig & 0x7f`）。

### `exit` / `exit_group`

- 记录 `exit_code & 0xff`。
- `clear_child_tid`：写 0 并 `futex_wake`。
- `robust_list`：遍历最多 128 项，对匹配当前 tid 的 futex 置 `FUTEX_OWNER_DIED`，原 `FUTEX_WAITERS` 置位时唤醒。
- 普通进程（`tgid == pid`）：置为 `Zombie`；无其他进程共享该 `FdTable` 时关闭管道/socket 读写端并唤醒等待者；父进程正在等待时唤醒并回收，否则保留僵尸项等待 `wait4`；按信号处置向父进程发送 `SIGCHLD`。
- 线程（`tgid != pid`）：不关闭共享 fd、不产生可等待僵尸，立即从任务表移除。
- 退出进程的旧地址空间进入 `deferred_space`，下一次切换后释放；详见 [调度](scheduling.md#退出空间延迟释放)。
- `exit_group` 当前调用与单任务 `exit` 相同的路径，不终止同线程组其他线程；线程组致命信号/`SIGKILL` 通过 `force_kill_locked` 终止整个线程组。

## PID 1 与内嵌 `/init`

- `task::run_init()` 确保 `/tmp` 存在，从 VFS 读取 `/init`，通过 ELF 加载器建立地址空间与用户栈，创建 PID 1 任务。
- `start_init` 启用 supervisor timer 后经 `enter_user_root_phys` 进入用户态。
- 内嵌 `/init`（`tests/user/init.c`）在 `/` 及子目录中查找 `*_testcode.sh` 测试组：
  - 按基础组名优先级稳定排序：`basic`、`busybox`、`lua`、`libcbench`、`cyclictest`、`iperf`、`netperf`、`lmbench`、`libctest`、`iozone`、`unixbench`、`ltp`，未知组在后。
  - 存在 busybox 可执行文件的组通过 `/bin/busybox sh <script>` 运行脚本；否则读取 `run-all.sh` 的 `tests="..."` 列表或扫描组目录中的 ELF 文件。
  - 每个测例打印 `Testing <name> :`，通过 `clone` + `execve` 启动并 `wait4` 等待；组起止标记与官方测试脚本格式一致，用于 `official-test` 校验。
- 全部任务结束后调度器调用 `hal::exit(0)`。

## 相关接口

- [kernel/task/process.md](../../interface/kernel/task/process.md)
- [kernel/task/elf.md](../../interface/kernel/task/elf.md)
- [kernel/task/init.md](../../interface/kernel/task/init.md)
- [kernel/task/api.md](../../interface/kernel/task/api.md)
- [tests/user.md](../../interface/tests/user.md)
- [测试流程](../testing.md)
