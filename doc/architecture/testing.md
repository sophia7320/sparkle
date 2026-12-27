# 构建与验证

[架构总览](README.md) / 构建与验证

## 构建入口

```sh
make all                 # 生成 kernel-rv 与 kernel-la
make kernel-rv           # riscv64 内核
make kernel-la           # loongarch64 内核
make run-riscv64         # QEMU 运行 riscv64 内核
make run-loongarch64     # QEMU 运行 loongarch64 内核
```

- 构建离线执行，`vendor-restore` 在编译前从 `vendor-hidden.tar` 恢复隐藏元数据。
- 工具链、QEMU 参数与完整 Makefile 变量见 [doc/build.md](../build.md)。
- 内存相关构建期配置（`FRAME_POOL_MB`、`HEAP_MB`、`FRAME_CACHE_PAGES`、`DMA_POOL_KB`）见 [内存分配](memory/allocation.md#编译期配置)。

## 测试目标

| 目标 | 覆盖范围 |
| --- | --- |
| `make check-block-rv` / `check-block-la` | 双架构块设备正确性测试（`sparkle-test-kernel` 的块测试路径） |
| `make smoke-block-rv` / `smoke-block-la` | EXT4 smoke 测试 |
| `make user-smoke` / `user-smoke-la` | 内嵌 `/init` 的 `write`/`getpid`/`exit` 冒烟路径 |
| `make basic-smoke` | riscv64 basic 测例冒烟 |
| `make official-test` | 官方测试镜像上的所选测试组（`GROUP`、`OFFICIAL_ARCH` 可选） |
| `make official-full` | 单次 QEMU 启动执行镜像中全部组并校验输出 |
| `make official-full-parallel` | 按组并行执行，每组独立 root/镜像/日志/端口 |

官方全量流程：

1. `make official-full-image OFFICIAL_ARCH=<arch>` 从 release 镜像生成测试盘并排除 `OFFICIAL_FULL_EXCLUDE`（默认 `ltp`）。
2. `make official-full-run OFFICIAL_ARCH=<arch>` 以 `-smp 1`、`-no-reboot` 和官方参数运行；`OFFICIAL_FULL_TIMEOUT=0` 关闭外部 timeout，要求 guest 自然关机。
3. 校验日志中 START/END 组标记与镜像脚本齐全；若包含 `basic` 组，额外运行 `test_runner.py` 并要求全部通过。
4. 最终日志扫描中的失败模式会令 `official-full-run` 返回非零；已知 `glibc libctest` 基线失败会使该检查返回非零，但自然关机状态仍为 0。

详细参数与并行 runner 行为见 [build.md](../build.md)。

## 当前验证结果

### 单次启动全量 glibc

| 架构 | 执行组数 | 自然关机 | 结果 |
| --- | --- | --- | --- |
| riscv64 | 11（basic、busybox、lua、libcbench、cyclictest、iperf、netperf、lmbench、libctest、iozone、unixbench） | `status 0` | 全部组执行完成；`make` 返回非零仅因已知 `glibc libctest` FAIL 模式 |
| loongarch64 | 11（同上） | `status 0` | 全部组执行完成；`make` 返回非零仅因已知 `glibc libctest` FAIL 模式 |

共同事实：

- 均使用 `OFFICIAL_FULL_TIMEOUT=0`，无外部 timeout、无 `kernel panic`、无 `Memory allocation failed`/`Exec format error` 等运行时错误。
- `unixbench` 在单次启动流程中进入最终段并自然结束；`iozone` 与 `unixbench` 位于组顺序后段。
- 当前 `glibc libctest` 保留 36 个基线/环境失败（含 locale 数据、动态 `pthread_cancel*` 缺 `libgcc_s.so.1`、LoongArch 静态 glibc 上游 `fwscanf`/`fgetwc_buffering` 缺陷等）；这些失败触发 `official-full-run` 的最终失败检测，不是内核实现回归。

### 近期阶段验证（glibc）

Stage 8-10 后的双架构 glibc 目标组验证（每组日志均有 `#### OS COMP TEST GROUP END` 标记，`make.log` 记录 `official-full-run: natural exit (status 0)`）：

| 架构 | 验证组 | 结果 |
| --- | --- | --- |
| riscv64 | basic、busybox、lua、libcbench、lmbench、netperf、cyclictest（7 组） | 全部自然关机；无 `kernel panic`、`Memory allocation failed`、`Exec format error` |
| loongarch64 | 同上 | 全部自然关机；无上述运行时错误 |

上述验证覆盖 VFS 路径解析/打开/管道热路径（Stage 8）、`AddressSpace::fork` 子页表直接构造（Stage 9）与 timer/wakeup 快速路径（Stage 10）。

### lmbench 性能（glibc）

当前结果（Stage 10 最终日志，单位微秒）：

| 指标 | riscv64 | loongarch64 |
| --- | --- | --- |
| Simple syscall | 5.17 | 4.64 |
| Simple stat | 23.71 | 26.26 |
| Simple fstat | 20.59 | 23.59 |
| Simple open/close | 28.69 | 26.85 |
| Select on 100 fd's | 39.09 | 35.58 |
| Pipe latency | 85.75 | 79.59 |
| Process fork+exit | 446.92 | 1023.17 |
| Process fork+execve | 556.70 | 1127.20 |

阶段对比（同一 lmbench 项，单位微秒；riscv64 / loongarch64）：

| 指标 | Stage 8 | Stage 9 | Stage 10 |
| --- | --- | --- | --- |
| Simple syscall | 6.14 / 5.55 | 6.14 / 5.55 | 5.17 / 4.64 |
| Simple stat | 24.69 / 27.27 | 24.68 / 27.27 | 23.71 / 26.26 |
| Simple fstat | 21.57 / 24.60 | 21.57 / 24.60 | 20.59 / 23.59 |
| Simple open/close | 30.64 / 28.67 | 30.64 / 28.68 | 28.69 / 26.85 |
| Select on 100 fd's | 40.07 / 37.11 | 40.07 / 37.11 | 39.09 / 35.58 |
| Pipe latency | 95.66 / 90.06 | 95.66 / 90.06 | 85.75 / 79.59 |
| Process fork+exit | 880.00 / 1782.25 | 453.85 / 1029.33 | 446.92 / 1023.17 |
| Process fork+execve | 991.83 / 1889.00 | 565.70 / 1136.00 | 556.70 / 1127.20 |

说明：Stage 8 对应 VFS 路径/打开/管道优化，Stage 9 对应 `AddressSpace::fork` 直接页表构造，Stage 10 对应 timer/wakeup 快速路径；数值取各阶段 final glibc lmbench 日志的 `latency measurements`，四舍五入到 0.01 µs。

### 分组验证

- 两架构 glibc `basic,busybox,lua,libcbench,netperf,lmbench,cyclictest` 分组运行均自然关机并通过（含 VFS 路径/管道、fork 页表构造与 timer/wakeup 验证）。
- 已覆盖验证：双架构 `check-block-rv/la`、`smoke-block-rv/la`；riscv64 glibc/musl 快速组、`iozone`、`unixbench`；loongarch64 全量 22 组自然退出记录。
- riscv64 `musl libctest` 217 项全部通过；loongarch64 `musl cyclictest` 因 rootfs musl libc 的 `sched_getparam`/`getscheduler`/`setscheduler` 返回 `-ENOSYS` 报调度参数错误，但进程自然退出且 hackbench 完成。

### 已知测试残留

| 项 | 状态 |
| --- | --- |
| `glibc libctest`（两架构） | 36 个已知基线/环境失败；见 [limits.md](limits.md) |
| `musl cyclictest`（loongarch64） | rootfs musl libc 调度参数系统调用缺失，非内核挂起 |
| `ltp` | 默认 `OFFICIAL_FULL_EXCLUDE=ltp`；尚未纳入常规全量镜像 |
| 官方工作流 | 使用 `OFFICIAL_FULL_TIMEOUT=0`/`OFFICIAL_TIMEOUT=0`；通过条件包含自然关机与日志检查 |

## 相关文档

- [doc/build.md](../build.md)：完整命令、变量、QEMU/GDB 与并行 runner。
- [已知限制](limits.md)
- [启动流程](boot.md)
