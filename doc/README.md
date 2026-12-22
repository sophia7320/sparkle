# sparkle 文档

sparkle 是一个用 Rust 编写的类 Linux 操作系统，采用框内核（framekernel）架构，目标是在 riscv64 与 loongarch64 的 QEMU 环境中提供现代、高性能、严格安全且兼容 POSIX 的内核，并能够运行 BusyBox 与评测测试集。

## 文档索引

- [architecture.md](architecture.md)：项目架构、crate 划分、启动流程与平台抽象。
- [build.md](build.md)：构建、运行方式与评测约束。
- [verification.md](verification.md)：Verus 形式化验证流程与约束。
- [../ROADMAP.md](../ROADMAP.md)：阶段目标与子里程碑。
- [../AGENTS.md](../AGENTS.md)：开发约定与多 Agent 协作规范。
