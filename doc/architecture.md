# 架构

## 设计原则

- 使用 Rust 编写，内核为 `no_std`、`no_main`。
- 采用框内核（framekernel）架构：全部 `unsafe` 代码集中在 `ostd` 内并封装为安全接口，`kernel` 及后续组件只使用安全 Rust。
- 内核构建不依赖第三方 crate，保证评测环境离线可编译。
- 面向 QEMU `virt` 平台，支持 riscv64 与 loongarch64。

## 组件划分

| 组件 | 类型 | 职责 |
| --- | --- | --- |
| `ostd/` | `no_std` 库 | 操作系统标准库：包含 `console`、`dma`、`hal`、`mmio`、`panic` 模块；提供启动入口、硬件平台抽象、串口输出、关机、panic handler，以及全部 `unsafe` 封装 |
| `kernel/` | `no_std` 二进制 | 内核主体：安全 Rust 实现，入口 `kernel_main` |
| `verified/` | 独立 `no_std` crate | Verus 验证的基础原语，不参与 `make all` |

后续组件（内存管理、调度、进程、VFS、系统调用、驱动等）按 crate 拆分，保持边界清晰。

## 硬件抽象层

`ostd/src/hal/` 集中所有硬件平台代码：

- `mod.rs`：按目标架构导出统一接口。
- `riscv64.rs`、`loongarch64.rs`：各架构实现，包含启动入口 `_start`、UART 串口输出、关机、内存屏障（`fence`），以及平台内存映射（`virtio_mmio_slots`、`pci_ecam`、`pci_mmio_window`）。
- `linker/<arch>.ld`：各架构链接脚本。

内存屏障由 `hal` 提供，不设独立的同步模块。

## 启动流程

内核入口符号为 `_start`，由 `ostd/src/hal/` 中各架构模块的 `global_asm!` 定义：

1. 设置栈指针为链接脚本定义的 `__stack_top`（64 KiB 栈）。
2. 清零 `.bss`（`__bss_start` 至 `__bss_end`）。
3. 调用 `kernel_main`。
4. `kernel_main` 返回后进入 `halt` 循环。

当前 `kernel_main` 输出 `Hello, world!` 后调用 `ostd::hal::exit(0)` 主动关机。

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
- 尚未实现物理页分配器、虚拟内存管理与用户态地址空间。

## 当前状态

- 已完成：双架构最小内核启动、串口输出、主动关机、评测构建流程、Verus 验证流程。
- 当前阶段目标与子里程碑见 `ROADMAP.md`。
