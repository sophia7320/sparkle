# sparkle 架构总览

sparkle 是面向 QEMU `virt` 平台的框内核（framekernel）操作系统，以 Rust 编写，目标架构为 riscv64 与 loongarch64。内核主体与用户态执行路径提供 Linux 兼容系统调用，能够完成官方评测流程：启动、挂载 EXT4 评测盘、解释并串行执行测试脚本、输出测试结果、自然关机。

交互式模块与流程可视化见 [visualization.html](visualization.html)。

## 分层结构

```mermaid
flowchart TB
    user["用户态 /init 与测试程序"] --> syscall["系统调用分派 kernel/src/syscall"]
    user --> trap["trap 入口与策略 kernel/src/trap.rs"]
    syscall --> fs["fs 文件系统与 fd"]
    syscall --> net["net loopback 网络"]
    syscall --> mm["mm 虚存与用户拷贝"]
    syscall --> task["task 任务、信号与调度"]
    fs --> driver["driver virtio 块/网络设备"]
    fs --> ostd_mm["ostd::mm 地址空间与物理帧"]
    mm --> ostd_mm
    task --> ostd_mm
    net --> fd["fs/fd 统一文件对象"]
    trap --> hal["ostd::hal 平台抽象"]
    driver --> virtio["virtio 协议库"]
    ostd_mm --> hal
    ostd --> hal
    kernel["kernel 安全 Rust"] --> ostd["ostd（全部 unsafe）"]
    kernel --> console["console 格式化输出"]
    kernel --> macros["syscall-macros 注解式分派"]
    virtio --> hw["QEMU virt：riscv64 / loongarch64"]
    hal --> hw
```

## 核心事实

| 维度 | 事实 |
| --- | --- |
| 语言与运行形态 | Rust `no_std`；内核与库均无宿主标准库依赖 |
| 内核模型 | 框内核；`unsafe` 仅存在于 `ostd/`，`kernel/` 只使用安全 Rust |
| 架构 | riscv64（Sv39）与 loongarch64（四级页表），均运行 QEMU `virt` 平台 |
| 调度 | 单 hart、内核态不可抢占；用户态可被 supervisor timer 抢占 |
| 安全与内存 | 类型化地址、页表页锁、内容页帧锁、COW、需求分页匿名映射 |
| 文件系统 | 只读 `ext4-view` 基础层 + 可写内存 overlay；独立 `/dev/shm` 内存文件系统 |
| 网络 | 进程内 loopback IPv4/IPv6 TCP/UDP；`virtio-net` 仅完成设备探测与队列配置 |
| 构建 | 离线构建；第三方依赖 vendored 在 `vendor/`，构建前恢复 `vendor-hidden.tar` |
| 测试 | 官方 glibc/musl 测试组由内嵌 `/init` 串行启动；两架构单次启动全量 glibc 11 组自然关机；Stage 10 双架构 glibc 七组目标验证通过；支持单次启动全量流程与分组并行 runner |
| 性能 | Stage 10 glibc lmbench（riscv64 / loongarch64，µs）：simple syscall 5.17 / 4.64、stat 23.71 / 26.26、fstat 20.59 / 23.59、open/close 28.69 / 26.85、select 100 fd 39.09 / 35.58、pipe latency 85.75 / 79.59、fork+exit 446.92 / 1023.17、fork+execve 556.70 / 1127.20；详见 [构建与验证](testing.md) |

## 阅读路径

| 目的 | 推荐路径 |
| --- | --- |
| 快速了解项目边界与设计约束 | [设计原则](principles.md) → [组件划分](components.md) |
| 理解内核如何启动并进入用户态 | [启动流程](boot.md) → [硬件抽象层](hal/README.md) |
| 修改内存管理、页表或 COW | [内存子系统](memory/README.md) → [地址空间与页表](memory/address_space.md) |
| 修改进程、调度、clone/exec 或信号 | [任务子系统](task/README.md) → [调度](task/scheduling.md) / [生命周期](task/lifecycle.md) / [信号](task/signals.md) |
| 修改 VFS、文件描述符或块设备 | [文件系统](fs/README.md) → [VFS 与实现](fs/vfs.md) / [fd 层](fs/fd.md) / [存储层](fs/storage.md) |
| 新增或修改系统调用 | [系统调用基础设施](syscalls.md) → 各子系统接口文档 |
| 运行或复核评测流程 | [构建与验证](testing.md) → [已知限制](limits.md) |

## 架构文档地图

| 文档 | 内容 | 关联接口 |
| --- | --- | --- |
| [principles.md](principles.md) | 设计原则、安全边界、离线依赖、零成本与工程约束 | [接口文档约定](../interface/README.md) |
| [components.md](components.md) | crate 职责、依赖方向、源码布局与构建产物 | [接口索引](../interface/README.md) |
| [boot.md](boot.md) | 启动链路、目标平台、设备与关机策略 | [HAL](hal/README.md) |
| [hal/README.md](hal/README.md) | 架构公共 HAL、平台边界与信号帧数据结构 | [ostd/hal](../interface/ostd/hal/mod.md) |
| [hal/riscv64.md](hal/riscv64.md) | riscv64 启动、内存图、trap、定时器与设备 | [ostd/hal/riscv64](../interface/ostd/hal/riscv64.md) |
| [hal/loongarch64.md](hal/loongarch64.md) | loongarch64 启动、内存图、trap、定时器与设备 | [ostd/hal/loongarch64](../interface/ostd/hal/loongarch64.md) |
| [hal/host.md](hal/host.md) | 主机回退桩与链接脚本 | [ostd/hal/host](../interface/ostd/hal/host.md) |
| [memory/README.md](memory/README.md) | 内存子系统地图、锁顺序与不变量 | [kernel/mm](../interface/kernel/mm.md) |
| [memory/allocation.md](memory/allocation.md) | 内核堆、物理页分配器、帧缓存、DMA 与配置 | [ostd/alloc](../interface/ostd/alloc.md)、[ostd/mm](../interface/ostd/mm/mod.md) |
| [memory/address_space.md](memory/address_space.md) | 页表、`PteMeta`、TLB、用户访问闭包与锁协议 | [ostd/mm/address_space](../interface/ostd/mm/address_space.md) |
| [memory/vm.md](memory/vm.md) | COW、`fork`、`brk`/`mmap`/`mprotect` 与 SysV 共享内存 | [kernel/mm](../interface/kernel/mm.md) |
| [task/README.md](task/README.md) | 任务子系统概览、`Process` 状态与相关入口 | [kernel/task](../interface/kernel/task/mod.md) |
| [task/scheduling.md](task/scheduling.md) | `TaskManager`、运行队列、timer 抢占与延迟释放 | [task/process](../interface/kernel/task/process.md) |
| [task/lifecycle.md](task/lifecycle.md) | `clone`/`fork`、`execve`、ELF、`wait4`/退出与 `/init` | [task/elf](../interface/kernel/task/elf.md)、[task/init](../interface/kernel/task/init.md) |
| [task/signals.md](task/signals.md) | 信号模型、`rt_sig*`、信号帧、`ITIMER_REAL` 与 futex | [task/api](../interface/kernel/task/api.md) |
| [task/io.md](task/io.md) | 管道、socketpair、`ppoll`/`pselect6` 与等待语义 | [kernel/fs/fd](../interface/kernel/fs/fd.md) |
| [fs/README.md](fs/README.md) | 文件系统总览、路径路由与锁边界 | [kernel/fs](../interface/kernel/fs/mod.md) |
| [fs/vfs.md](fs/vfs.md) | `Vfs` trait、`RootFs`、overlay、procfs/devfs、挂载语义 | [kernel/fs/vfs](../interface/kernel/fs/vfs.md)、[fs_impls](../interface/kernel/fs/fs_impls.md) |
| [fs/fd.md](fs/fd.md) | `FileObject`、共享描述、`DetachedFile`、文件相关系统调用 | [kernel/fs/fd](../interface/kernel/fs/fd.md) |
| [fs/storage.md](fs/storage.md) | `virtio-blk`、EXT4 只读层、缓存与块设备测试 | [driver/virtio](../interface/kernel/driver/virtio.md)、[fs/ext4](../interface/kernel/fs/ext4.md) |
| [syscalls.md](syscalls.md) | 注解分派、C ABI、系统调用覆盖与兼容占位 | [kernel/syscall](../interface/kernel/syscall.md)、[kernel/README](../interface/kernel/README.md) |
| [network.md](network.md) | loopback TCP/UDP、socket fd 集成与 `virtio-net` 状态 | [kernel/net](../interface/kernel/net/mod.md)、[net/api](../interface/kernel/net/api.md) |
| [testing.md](testing.md) | 构建目标、官方测试流程与当前验证结果 | [build.md](../build.md) |
| [limits.md](limits.md) | 按子系统汇总的已知限制与兼容占位 | 各主题页的“已知边界” |

## 术语

| 术语 | 含义 |
| --- | --- |
| `ostd` | 操作系统标准库；集中全部 `unsafe`、平台适配、地址空间与同步原语 |
| 框内核 | 以便宜的安全接口封装底层 unsafe 操作，内核主体保持安全 Rust |
| `TaskManager` | 全局任务表与调度状态；后续文档与代码统一使用该名称 |
| `SharedSpace` | 可被 `CLONE_VM` 共享的地址空间与 `MmState` 包装 |
| `RootFs` | 全局安装的 VFS 实现；按路径路由到 overlay、procfs、devfs、shm 组件 |
| `FileDescription` | 共享的文件/目录打开描述；`Arc` 共享偏移与状态标志 |
| `DetachedFile` | 解除链接且仍被打开的描述所持有的内存快照 |
| 根页表页号 | `RootPageNumber`；与页表页存储分离保存的根页表物理页号 |
| 页表页锁 | 每个 `TablePage` 独立 `RwLock<()>`，保护 PTE 与 `PteMeta` |
| 内容页帧锁 | 按物理页号索引的全局 `RwLock<()>` 表，保护用户页框内容 |
| HAL | `ostd::hal` 架构无关平台接口及架构实现 |

## 相关入口

- [接口文档索引](../interface/README.md)：按 crate 与源码目录组织的签名、不变量与错误契约。
- [构建与测试手册](../build.md)：工具链、QEMU 参数、Makefile 目标与官方测试命令。
- [路线图](../../ROADMAP.md)：阶段目标与里程碑。
- [开发约定](../../AGENTS.md)：代码与协作规则。
