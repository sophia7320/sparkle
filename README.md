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

已完成双架构最小内核、框内核基础、virtio-blk 驱动、只读 EXT4、注解式 syscall 框架，以及 riscv64 用户态 `write`/`exit`/`getpid` 垂直切片，并已跑通 basic 的 `getpid` 测例。详细进度见 [ROADMAP.md](ROADMAP.md)。

## 快速开始

```sh
make all              # 生成 kernel-rv 与 kernel-la
make run-riscv64      # 在 QEMU 运行 riscv64 内核
make run-loongarch64  # 在 QEMU 运行 loongarch64 内核
make check-block      # 块设备正确性测试
make smoke-block      # EXT4 smoke 测试
make user-smoke       # 用户态冒烟测试
```

工具链、环境依赖、测试目标与评测约束见 [doc/build.md](doc/build.md)。

## 架构概览

- `ostd/`：操作系统标准库，集中全部 `unsafe`，提供硬件抽象、内存管理、DMA、MMIO 与同步原语
- `kernel/`：安全 Rust 编写的内核主体，按 `fs`、`mm`、`task`、`hal`、`sync`、`syscall` 划分
- `console/`、`virtio/`、`syscall-macros/`：控制台、块设备驱动与系统调用过程宏
- `tests/`：独立自测 crate，按 feature 可选链接进内核
- `vendor/`：离线第三方依赖

详细设计见 [doc/architecture.md](doc/architecture.md)。

## 文档

- [doc/architecture.md](doc/architecture.md)：架构、内存管理、系统调用与硬件抽象
- [doc/build.md](doc/build.md)：工具链、构建目标与评测约束
- [ROADMAP.md](ROADMAP.md)：阶段目标与里程碑
- [AGENTS.md](AGENTS.md)：开发约束与协作规范
