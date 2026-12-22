# 架构

## 设计原则

- 使用 Rust 编写，内核为 `no_std`、`no_main`。
- 采用框内核（framekernel）架构：全部 `unsafe` 代码集中在 `ostd` 内并封装为安全接口，`kernel` 及后续组件只使用安全 Rust。
- 第三方依赖以源码形式 vendored 在 `vendor/`，构建离线进行。
- 面向 QEMU `virt` 平台，支持 riscv64 与 loongarch64。

## 组件划分

| 组件 | 类型 | 职责 |
| --- | --- | --- |
| `ostd/` | `no_std` 库 | 操作系统标准库：包含 `alloc`、`console`、`dma`、`hal`、`mmio`、`panic` 模块；提供启动入口、硬件平台抽象、串口输出、关机、panic handler，以及全部 `unsafe` 封装 |
| `virtio/` | `no_std` 库 | virtio 传输、队列与块设备驱动，包含已验证的队列布局、请求校验与块设备状态机 |
| `kernel/` | `no_std` 二进制 | 内核主体：安全 Rust 实现，入口 `kernel_main` |
| `tests/` | `no_std` 库（`sparkle-tests`） | 集成测试：块设备正确性测试与 EXT4 smoke 测试，作为 `kernel` 的可选依赖，仅在 `selftest` feature 下链接 |
| `verified/` | workspace crate（`sparkle-verified`） | Verus 验证的基础原语，不参与 `make all` |

后续组件（内存管理、调度、进程、VFS、系统调用等）按 crate 拆分，保持边界清晰。

## 内核源码布局

- `kernel/src/main.rs`：`kernel_main` 先调用 `mm::init()`，再调用链接进来的 `main`，之后调用 `hal::exit(0)`。
- `kernel/src/kmain.rs`：定义链接入口 `main`；仅在 `selftest` feature 下调用 `sparkle_tests`（启用 `block-correctness` 时运行块设备正确性测试，否则运行 EXT4 smoke 测试）。
- `kernel/src/fs/`：`ext4.rs` 将 virtio 块设备适配为 `ext4_view::Ext4Read`，挂载只读 `ext4-view` 文件系统。
- `kernel/src/mm/`：将 `ostd::alloc::KernelAllocator` 注册为 `#[global_allocator]`，`init()` 初始化 `ostd` 堆。
- `kernel/src/hal/`、`sync/`、`task/`、`syscall/`：内核侧平台适配、同步原语、任务与系统调用模块。

## 硬件抽象层

`ostd/src/hal/` 集中所有硬件平台代码：

- `mod.rs`：按目标架构导出统一接口。
- `riscv64.rs`、`loongarch64.rs`：各架构实现，包含启动入口 `_start`、UART 串口输出、关机、内存屏障（`fence`），以及平台内存映射（`virtio_mmio_slots`、`pci_ecam`、`pci_mmio_window`）。
- `linker/<arch>.ld`：各架构链接脚本。

内存屏障由 `hal` 提供。

## 启动流程

内核入口符号为 `_start`，由 `ostd/src/hal/` 中各架构模块的 `global_asm!` 定义：

1. 设置栈指针为链接脚本定义的 `__stack_top`（64 KiB 栈）。
2. 清零 `.bss`（`__bss_start` 至 `__bss_end`）。
3. 调用 `kernel_main`。
4. `kernel_main` 返回后进入 `halt` 循环。

`kernel_main` 调用 `mm::init()` 初始化堆，然后调用 `main`；`main` 返回后调用 `ostd::hal::exit(0)` 主动关机。

## 目标平台

| 架构 | Rust target | 加载地址 | 引导方式 |
| --- | --- | --- | --- |
| riscv64 | `riscv64gc-unknown-none-elf` | `0x80200000` | OpenSBI（`-bios default`），S-mode |
| loongarch64 | `loongarch64-unknown-none` | `0x200000` | QEMU 直接加载 ELF |

### 平台设备

| 功能 | riscv64 | loongarch64 |
| --- | --- | --- |
| 串口（16550） | MMIO `0x10000000` | MMIO `0x1fe001e0` |
| 关机 | SBI SRST（`ecall`，EID `0x53525354`，shutdown） | ACPI GED S5（`0x100e001c` 写 `0x34`） |
| 待机 | `wfi` | `spin_loop` |

## 内存与地址空间

- 当前内核运行在物理地址直接访问状态（identity mapping），尚未启用页表。
- 内核镜像布局由 `ostd/src/hal/linker/<arch>.ld` 定义：`.text`（入口段保留）、`.rodata`、`.data`、`.bss`、`.stack`（64 KiB）。
- 堆分配器：`ostd::alloc` 封装 `buddy_system_allocator` 的 `LockedHeap<32>`，静态 2 MiB 堆位于 `.bss`，通过 `KernelAllocator` 实现 `GlobalAlloc`；内核 `mm` 注册并初始化该分配器。
- 文件系统：只读挂载 `ext4-view` 1.0.0，经 `kernel/src/fs/ext4.rs` 适配 virtio 块设备。
- 尚未实现物理页分配器、虚拟内存管理与用户态地址空间。

## 当前状态

- 已完成：双架构最小内核启动、串口输出、主动关机、堆分配器、virtio 块设备驱动、只读 EXT4 挂载、块设备测试与 Verus 验证流程。
- 当前阶段目标与子里程碑见 `ROADMAP.md`。
