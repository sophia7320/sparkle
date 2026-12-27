# sparkle 文档

sparkle 是用 Rust 编写的类 Linux 操作系统，采用框内核（framekernel）架构，目标是在 riscv64 与 loongarch64 的 QEMU 环境中提供现代、高性能、严格安全且兼容 POSIX 的内核，并能够运行 BusyBox 与评测测试集。

文档按“架构行为 → 接口契约 → 构建验证”分层组织：架构文档解释职责、数据流、锁协议与系统边界；接口文档给出当前源码的类型/方法/函数签名、不变量与错误规则；构建文档给出命令、参数与评测流程。

## 文档门户

| 入口 | 内容 | 适合场景 |
| --- | --- | --- |
| [architecture/README.md](architecture/README.md) | 架构总览、分层图、核心事实、阅读路径与术语 | 第一次阅读或查找主题入口 |
| [architecture/visualization.html](architecture/visualization.html) | 单文件离线交互式架构可视化：分层图、模块详情、关键流程、系统调用筛选 | 需要可视化浏览或演示 |
| [demo.html](demo.html) | 网页动态演示：8 幕自动播放、可暂停/切换/重播，覆盖架构边界、系统调用、内存、任务、VFS/网络、实测性能与验证 | 代替视频快速观看或演示 |
| [interface/README.md](interface/README.md) | 按 crate 与源码目录组织的接口约定：结构体、trait、方法/函数、锁、错误与信任边界 | 修改实现前核对契约 |
| [build.md](build.md) | 工具链、构建期配置、Makefile/QEMU/GDB、官方测试与评测约束 | 构建、运行与评测 |
| [ai-statement.md](ai-statement.md) | AI 工具使用说明：工具与版本、长文交互方式、主要提示词、并行开发与责任声明 | 提交材料与评审参考 |
| [../ROADMAP.md](../ROADMAP.md) | 阶段目标与里程碑 | 了解方向与阶段计划 |
| [../AGENTS.md](../AGENTS.md) | 代码风格、协作与多 Agent 规则 | 参与开发 |

## 架构主题导航

```mermaid
flowchart LR
    portal["doc/README.md"] --> overview["architecture/README.md"]
    overview --> principles["设计原则"]
    overview --> components["组件划分"]
    overview --> boot["启动流程"]
    overview --> hal["HAL：riscv64 / loongarch64 / host"]
    overview --> memory["内存：分配 / 地址空间 / 虚存"]
    overview --> task["任务：调度 / 生命周期 / 信号 / IO 等待"]
    overview --> fs["文件系统：VFS / fd / 存储"]
    overview --> syscalls["系统调用"]
    overview --> network["网络"]
    overview --> verification["构建与验证"]
    overview --> limits["已知限制"]
```

### 架构主题

- [设计原则](architecture/principles.md)：框内核安全边界、平台模型、离线依赖、零成本约束、锁规则与文档契约。
- [组件划分与源码布局](architecture/components.md)：crate 职责、依赖方向、内核/ostd/tests 目录与构建产物。
- [启动流程与目标平台](architecture/boot.md)：`_start` → `kernel_main` → 文件系统 → `/init`，平台设备表与关机策略。
- [HAL](architecture/hal/README.md)：公共平台接口；[riscv64](architecture/hal/riscv64.md)、[loongarch64](architecture/hal/loongarch64.md)、[host 与链接脚本](architecture/hal/host.md)。
- [内存子系统](architecture/memory/README.md)：[分配与帧](architecture/memory/allocation.md)、[地址空间与用户访问](architecture/memory/address_space.md)、[COW 与虚存](architecture/memory/vm.md)。
- [任务子系统](architecture/task/README.md)：[调度](architecture/task/scheduling.md)、[生命周期与 ELF](architecture/task/lifecycle.md)、[信号与定时](architecture/task/signals.md)、[IO 等待](architecture/task/io.md)。
- [文件系统](architecture/fs/README.md)：[VFS 与实现](architecture/fs/vfs.md)、[fd 与系统调用语义](architecture/fs/fd.md)、[存储层](architecture/fs/storage.md)。
- [系统调用基础设施](architecture/syscalls.md)：注解式分派、C ABI、子系统覆盖与兼容占位。
- [网络子系统](architecture/network.md)：loopback TCP/UDP、socket fd 集成、`virtio-net` 状态。
- [构建与验证](architecture/testing.md)：测试目标、单次启动全量流程与当前验证结果。
- [已知限制](architecture/limits.md)：按子系统汇总的边界与兼容占位。

## 接口文档导航

- [kernel/README.md](interface/kernel/README.md)：内核接口索引、系统调用映射表、分派顺序、锁规则与当前限制。
- [ostd 文档](interface/ostd/lib.md)：操作系统标准库接口；按 `hal/`、`mm/`、`sync`、`alloc`、`dma`、`mmio` 等目录组织。
- [virtio 文档](interface/virtio/lib.md)：块/网络协议、队列与传输契约。
- [console/lib.md](interface/console/lib.md)、[syscall-macros/lib.md](interface/syscall-macros/lib.md)、[tests/lib.md](interface/tests/lib.md)：其他 crate 接口。

## 快速开始

```sh
make all                    # 生成 kernel-rv 与 kernel-la
make run-riscv64            # 在 QEMU 运行 riscv64 内核
make run-loongarch64        # 在 QEMU 运行 loongarch64 内核
make check-block            # 双架构块设备正确性测试
make official-full-parallel # 官方全量分组并行（JOBS/OFFICIAL_ARCH 可选）
```

完整构建与测试命令见 [build.md](build.md) 与 [构建与验证](architecture/testing.md)。
