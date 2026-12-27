# `tests/user` 用户态夹具

源码：`tests/user/init.c`、`tests/user/init_start.S`、`tests/user/hello.S`。

内核构建期编译并嵌入的用户态程序；`init.c` + `init_start.S` 构成内嵌 `/init`，作为测试启动器；`hello.S` 为独立用户态冒烟程序。

## `init.c` 与 `init_start.S`

### 入口与运行时

- `init_start.S`：定义 `_start`。loongarch64 清 `$fp`，riscv64 设置 `__global_pointer$`；调用 `init_main`；返回后以 `a7 = 93` 执行退出系统调用（`syscall 0`/`ecall`）并自旋。
- `init.c` 定义 `int init_main(void)`，无 libc 依赖：
  - 提供 `memset`/`memcpy` 符号（`void *memset(void *, int, usize)`、`void *memcpy(void *, const void *, usize)`）供编译器生成代码使用。
  - 内联 `syscall6(num, a0..a5)`：riscv64 使用 `ecall`（`a7` 编号），loongarch64 使用 `syscall 0`（`a7` 编号，破坏 `$t0..$t8` 标记）。
  - 使用 Linux asm-generic 系统调用号：`read=63`、`write=64`、`openat=56`、`close=57`、`chdir=49`、`getdents64=61`、`exit=93`、`clone=220`、`execve=221`、`wait4=260`。
  - 常驻静态缓冲：`MAX_GROUPS = 64`、`MAX_CASES = 64`、`NAME_LEN = 64`、`PATH_LEN = 256`、`FILE_BUF = 8192`、`DIR_BUF = 4096`；不使用堆分配。

### 组发现（`init_main` → `discover_groups`）

1. 扫描根目录 `/`，收集非目录项中形如 `<name>_testcode.sh` 的组名（`group_count < MAX_GROUPS`）。
2. 根目录无匹配时，扫描根下一层非隐藏子目录（如 `glibc`、`musl`），将其中 `<name>_testcode.sh` 记为 `<subdir>/<name>`。
3. 仍无组时回退为单组 `basic`。
4. `sort_groups` 按组基础名优先级进行稳定插入排序：`basic`、`busybox`、`lua`、`libcbench`、`cyclictest`、`iperf`、`netperf`、`lmbench`、`libctest`、`iozone`、`unixbench`、`ltp`；未匹配组排在已列组之后。长耗时组靠后，单次启动的总时间预算内先执行短组与高价值组。
5. 依次对每个组调用 `run_group`。

### 组执行（`run_group`）

- 计算脚本路径 `/<group>_testcode.sh`、脚本父目录与 busybox 路径（优先脚本父目录下的 `busybox`，回退 `/busybox`）。
- 若组路径不是目录且脚本与 busybox 均存在：`clone` 子进程，`chdir` 到脚本父目录，`execve(busybox, ["busybox", "sh", <script>])`，父进程 `wait4`；失败时打印 `init: exec busybox failed` 并 `exit(1)`。
- 否则：
  - 组标签：含 `/` 的组名 `<sub>/<name>` 生成 `<name>-<sub>`；否则为组名本身。
  - 输出 `#### OS COMP TEST GROUP START <label> ####`。
  - 解析组目录下的 `run-all.sh`（`parse_run_all`）；无结果则扫描组目录中的 ELF 可执行文件（`scan_group_dir`）。
  - `chdir` 到组目录，串行执行每个用例：`run_case` 输出 `Testing <name> :`，`clone` 子进程 `execve(/<group>/<name>, [/<group>/<name>])`（失败 `exit(1)`），父进程 `wait4(pid)`。
  - 执行完 `chdir("/")` 并输出 `#### OS COMP TEST GROUP END <label> ####`。

### 约束

- 仅使用上述系统调用；不依赖 BusyBox sh 启动测试（仅当组脚本与 busybox 均存在时使用脚本分支）。
- 静态缓冲区上限固定：组/用例各最多 64、路径 256 字节、目录缓冲 4096 字节、文件缓冲 8192 字节。
- 信任边界：磁盘上的测试脚本、ELF 可执行文件与 `busybox`；`clone`/`execve`/`wait4` 语义由内核提供。

## `hello.S` 冒烟程序

- 独立用户态程序，`_start` 按架构分别实现：
  1. `write(1, "user start\n")`（`a7 = 64`）。
  2. `getpid()`（`a7 = 172`），期望返回 `2`；不等则跳转 `fail`。
  3. `write(1, "user write: OK\n")`。
  4. `exit(0)`（`a7 = 93`）。
  - `fail` 分支 `exit(1)`，随后自旋。
- 仅依赖 `write`/`getpid`/`exit` 系统调用；用于 `make user-smoke`/`user-smoke-la` 的用户态入口与系统调用冒烟验证。
