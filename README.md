# sparkle

sparkle 是一个用 Rust 编写的现代类 Linux 操作系统，面向操作系统大赛与 QEMU `virt` 平台。项目采用框内核（framekernel）架构，以安全 Rust 为核心，目标是在 riscv64 与 loongarch64 上提供 POSIX 风格接口并运行 BusyBox。

## 目标

- 完整支持官方评测流程：启动、挂载 EXT4 评测盘、解释并串行执行测试脚本、输出结果、主动关机
- 现代、高性能的内核实现
- 严格的安全保证：`unsafe` 集中隔离在 `ostd`
- 遵循 POSIX/Linux 语义，兼容系统调用，最终运行 BusyBox
- 支持 riscv64 与 loongarch64（QEMU `virt`）
- 离线、自包含构建，第三方依赖以源码形式 vendored

## 当前状态

已完成双架构（riscv64/loongarch64）内核与用户态执行路径：框内核基础设施、多级页表与 trap、supervisor timer 中断与用户态定时抢占、可配置内核堆/物理页池/帧缓存/DMA 池、页表页锁与内容页帧锁、COW 只读保护与需求分页匿名 `mmap`、`TaskManager` 单 hart 调度与 clone/fork/execve/wait4、线程共享地址空间与生命周期、信号（`rt_sigaction`/`rt_sigprocmask`/`rt_sigreturn`、`rt_sigframe` 与 trampoline、`SIGSEGV`/`SIGCHLD`/`SIGALRM`）、`ITIMER_REAL` 间隔定时器与阻塞等待 `EINTR`、futex、`ppoll`/`pselect6` 就绪与超时、有界管道与 socketpair、loopback IPv4/IPv6 TCP/UDP 网络栈（`iperf` 6/6）、共享 `FileDescription`/`FdTable`/`FileObject` 的 fd 层与解除链接文件快照保留、EXT4 只读挂载与内存 overlay（含 `/usr/lib`/`/usr/lib64` 映射）/procfs/devfs（`/dev/urandom`、`/tmp`、`O_TRUNC`、`O_TMPFILE`）VFS、virtio-blk MMIO/PCI 驱动与 virtio-net 设备基础（未接入网络栈）、注解式与手工 syscall 框架及 109 个已注册系统调用，以及内嵌 `/init` 测试驱动与官方全量并行 runner；包含 frame-lock/COW 回归测试。当前官方测试通过 `busybox`、`lua`、`libcbench`、`iperf`、`iozone`、`netperf`、`lmbench`、`cyclictest`；`basic`（`test_pipe` 输出交错）、`libctest`（`rt_sigtimedwait` 未注册、`wait4` 状态位域不完整）与 `unixbench`（`execl` envp 触发 `EFAULT`，`-icount` 下 300 秒超时发生在 `FS_READ_SMALL` 之后、`FS_COPY_SMALL` 之前）仍未通过；loongarch64 静态 glibc `fwscanf` 为上游缺陷。已知限制包括单 hart 无 SMP/内核抢占、信号无排队且无 `sigaltstack`/`rt_sigtimedwait`、解除链接保留为路径键控内存快照而非真实 inode 引用、文件系统写入仅保存在内存 overlay。详细设计见 [doc/architecture.md](doc/architecture.md)，阶段进度见 [ROADMAP.md](ROADMAP.md)。

## 快速开始

```sh
make all              # 生成 kernel-rv 与 kernel-la
make run-riscv64      # 在 QEMU 运行 riscv64 内核
make run-loongarch64  # 在 QEMU 运行 loongarch64 内核
make check-block      # 双架构块设备正确性测试
make smoke-block      # 双架构 EXT4 smoke 测试
make user-smoke       # riscv64 用户态 write/getpid/exit 冒烟测试
make user-smoke-la    # loongarch64 用户态 write/getpid/exit 冒烟测试
make basic-smoke      # riscv64 basic 测例冒烟测试（需本地测试仓库）
make official-test    # 官方测试流程（默认 riscv64，GROUP/OFFICIAL_ARCH 可选）
make official-full-parallel # 官方全量分组并行（JOBS/OFFICIAL_GROUP/OFFICIAL_FULL_PORT_BASE 可选）
```

工具链、环境依赖、测试目标与评测约束见 [doc/build.md](doc/build.md)。

## 架构概览

- `ostd/`：操作系统标准库，集中全部 `unsafe`，提供硬件抽象、内存管理、DMA、MMIO 与同步原语
- `kernel/`：安全 Rust 编写的内核主体，按 `driver`、`fs`、`mm`、`net`、`task`、`hal`、`sync`、`syscall`、`trap` 划分
- `console/`、`virtio/`、`syscall-macros/`：控制台、block/net 协议库与系统调用过程宏
- `tests/`：独立自测 crate（`sparkle-tests`），提供自测库与 `sparkle-test-kernel` 测试内核二进制，包含页分配器、frame-lock/COW 回归、block/ext4 测试，以及内嵌 `/init` 源码与 `hello.S` 用户态冒烟程序；测试内核链接 `sparkle-kernel` 与 `sparkle-tests`，不参与普通内核启动
- `vendor/`：离线第三方依赖

详细设计见 [doc/architecture.md](doc/architecture.md)。

## 文档

- [doc/architecture.md](doc/architecture.md)：架构、内存与需求分页、进程与文件系统、loopback 网络栈、系统调用覆盖、硬件抽象与当前限制
- [doc/build.md](doc/build.md)：工具链、构建期配置、构建与调试目标、官方测试流程与评测约束
- [ROADMAP.md](ROADMAP.md)：阶段目标与里程碑
- [AGENTS.md](AGENTS.md)：开发约束与协作规范
