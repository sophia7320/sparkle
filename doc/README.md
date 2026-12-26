# sparkle 文档

sparkle 是一个用 Rust 编写的类 Linux 操作系统，采用框内核（framekernel）架构，目标是在 riscv64 与 loongarch64 的 QEMU 环境中提供现代、高性能、严格安全且兼容 POSIX 的内核，并能够运行 BusyBox 与评测测试集。

## 文档索引

- [architecture.md](architecture.md)：设计原则、组件划分、内核子系统、系统调用覆盖、内存/COW 与需求分页、进程与文件系统、loopback 网络栈、启动流程、目标平台及当前限制。
- [build.md](build.md)：工具链与交叉编译依赖、构建期内存配置、Makefile 目标、QEMU/GDB 调试、官方测试镜像与 QEMU 参数、评测约束。
- [../ROADMAP.md](../ROADMAP.md)：阶段目标与子里程碑。
- [../AGENTS.md](../AGENTS.md)：开发约定与多 Agent 协作规范。
