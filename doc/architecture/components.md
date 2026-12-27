# 组件划分与源码布局

[架构总览](README.md) / 组件划分

## 组件职责

| 组件 | 形态 | 职责 |
| --- | --- | --- |
| `ostd/` | `no_std` 库 | 操作系统标准库：`alloc`、`config`、`dma`、`hal`、`mm`、`mmio`、`sync`、`task`；启动入口、平台抽象、串口、关机、单调时间、timer、页表/地址空间、trap 入口与信号帧编解码、用户态进入封装以及全部 `unsafe` |
| `console/` | `no_std` 库（`sparkle-console`） | 基于 `ostd::hal::console_write` 的格式化控制台、`print!`/`println!` 宏 |
| `virtio/` | `no_std` 库 | 硬件无关 virtio 协议、队列、块设备与网络设备基础：`DmaBuffer`、`Transport` trait、`VirtioBlk`、`VirtioNet`；不依赖 `ostd` |
| `kernel/` | `no_std` 库 + 二进制（`sparkle-kernel`） | 内核主体：`driver`、`fs`、`hal`、`logging`、`mm`、`net`、`panic`、`sync`、`syscall`、`task`、`trap` |
| `tests/` | `no_std` 库 + 二进制（`sparkle-tests`） | 页分配器、frame-lock/COW、块设备正确性、EXT4 smoke 测试；`tests/user/` 提供内嵌 `/init` 与用户态冒烟程序 |
| `syscall-macros/` | 过程宏库（`sparkle-syscall-macros`） | `#[syscall_api]`、`#[syscall(Name, Num)]` 声明与分派代码生成 |

## 依赖方向

```mermaid
flowchart LR
    kernel["kernel"] --> ostd["ostd"]
    kernel --> console["console"]
    kernel --> virtio["virtio"]
    kernel --> macros["syscall-macros"]
    console --> ostd
    tests["tests"] --> kernel
    tests --> ostd
    virtio --> hw["设备抽象 / 无 ostd 依赖"]
    kernel --> hal["kernel::hal facade"] --> ostd
```

- `kernel` 是唯一实现操作系统策略与子系统的 crate；它不依赖 `tests`。
- `virtio` 只依赖自身与 `no_std` 环境，传输/DMA 由 `kernel::driver` 适配。
- `kernel::hal` 不实现平台代码，只重导出 `ostd::hal::*`；架构条件编译只出现在 `ostd/src/hal/**`。
- `tests` 是被测试内核链接的独立 crate；普通内核二进制不包含测试入口。

## 内核源码布局

| 路径 | 职责 | 详细文档 |
| --- | --- | --- |
| `kernel/src/lib.rs` | 导出 `driver`、`fs`、`hal`、`logging`、`mm`、`net`、`panic`（私有）、`sync`（私有）、`syscall`（私有）、`task`、`trap`（私有） | [syscalls.md](syscalls.md) |
| `kernel/src/main.rs` | `kernel_main`：日志 → 内存 → 用户态路径（`fs::init`、`task::run_init`）→ `hal::exit(0)` | [boot.md](boot.md) |
| `kernel/src/panic.rs` | `#[panic_handler]`：日志打印后 `hal::exit(1)` | [boot.md](boot.md) |
| `kernel/src/trap.rs` | `__sparkle_trap_rust`：timer、写故障/COW、系统调用、页故障、用户信号投递 | [boot.md](boot.md)、[task/signals.md](task/signals.md) |
| `kernel/src/mm/` | 全局分配器注册、堆/页池初始化、`copy_from_user`/`copy_to_user`、虚存系统调用 | [memory/README.md](memory/README.md) |
| `kernel/src/task/` | `TaskManager`、`Process`、`SharedSpace`、`clone`/`execve`、ELF、信号、定时器、rlimit、`/init` | [task/README.md](task/README.md) |
| `kernel/src/fs/` | EXT4 适配、VFS trait 与 `RootFs` 组件、`fd` 层、文件系统系统调用 | [fs/README.md](fs/README.md) |
| `kernel/src/net/` | loopback IPv4/IPv6 TCP/UDP、socket 队列与网络系统调用手工分派 | [network.md](network.md) |
| `kernel/src/driver/` | `virtio::Transport`、`DmaBuffer` 适配与 `probe_block`/`probe_net` | [fs/storage.md](fs/storage.md) |
| `kernel/src/hal/` | `ostd::hal` 的重导出 facade | [hal/README.md](hal/README.md) |
| `kernel/src/sync/` | 内核同步原语与 `api.rs` 占位 | [syscalls.md](syscalls.md) |
| `kernel/src/syscall/` | `SyscallArgs`、`Errno`、用户字符串读取、子系统 `api::dispatch` 路由 | [syscalls.md](syscalls.md) |
| `kernel/src/logging.rs` | 基于 `log` 的控制台日志 | [components.md](components.md) |

每个内核子系统目录包含 `api.rs` 作为该子系统的系统调用 API 模块；`net/api.rs` 手工分派，其余为注解式宏生成（见 [系统调用基础设施](syscalls.md)）。

## ostd 源码布局

| 路径 | 职责 | 接口文档 |
| --- | --- | --- |
| `ostd/src/alloc.rs` | 静态内核堆与 `KernelAllocator` | [alloc.md](../interface/ostd/alloc.md) |
| `ostd/src/config.rs` | 编译期环境变量解析 | [config.md](../interface/ostd/config.md) |
| `ostd/src/dma.rs` | 静态 DMA 池与 `DmaBuffer` | [dma.md](../interface/ostd/dma.md) |
| `ostd/src/mmio.rs` | `MmioRegion` volatile 访问 | [mmio.md](../interface/ostd/mmio.md) |
| `ostd/src/sync.rs` | `Mutex`、`RwLock`、`SingleHart` | [sync.md](../interface/ostd/sync.md) |
| `ostd/src/task.rs` | 用户态进入封装 | [task.md](../interface/ostd/task.md) |
| `ostd/src/mm/` | 地址类型、帧分配、`FrameTracker`、帧缓存、frame-lock、`AddressSpace` | [mm/mod.md](../interface/ostd/mm/mod.md) |
| `ostd/src/hal/` | HAL 公共接口与 riscv64/loongarch64/host 实现、链接脚本 | [hal/README.md](hal/README.md) |

## tests 与用户态夹具

| 路径 | 职责 |
| --- | --- |
| `tests/src/page.rs` | 页分配器自测 |
| `tests/src/frame_lock.rs` | frame-lock 范围/互斥、多页用户访问锁、只读页拒绝写入、COW 解析/权限扩展/跨页回归 |
| `tests/src/block.rs` | 块设备读写、错误路径与越界测试 |
| `tests/src/ext4.rs` | EXT4 超级块、根目录与文件读取 smoke 测试 |
| `tests/src/lib.rs` | `run_disk_tests` 按磁盘超级块魔数选择 EXT4 smoke 或块设备正确性测试 |
| `tests/src/main.rs` | 测试内核入口 `kernel_main`：日志 → 内存 → 页/帧自测 → 磁盘测试 → `hal::exit(0)` |
| `tests/user/` | `init.c`、`init_start.S` 构成内嵌 `/init`；`hello.S` 为 `user-smoke` 夹具 |

## 构建产物与入口

| 产物 | 入口 | 说明 |
| --- | --- | --- |
| `kernel-rv` / `kernel-la` | `kernel/src/main.rs::kernel_main` | `make kernel-rv` / `make kernel-la` 生成的普通内核 |
| `sparkle-test-kernel` | `tests/src/main.rs::kernel_main` | 链入 `sparkle-kernel` 与 `sparkle-tests`，仅用于测试 |
| 内嵌 `/init` | `tests/user/init.c` | 构建期由 `kernel/build.rs` 编译为目标架构 ELF 并嵌入内核 |

构建命令与变量见 [构建与验证](testing.md) 与 [doc/build.md](../build.md)。
