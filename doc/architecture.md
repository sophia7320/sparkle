# 架构

## 设计原则

- 使用 Rust 编写，内核为 `no_std`、`no_main`。
- 采用框内核（framekernel）架构：硬件与内存相关的 `unsafe` 操作集中在 `ostd` 内并封装为安全接口；`kernel` 及后续组件只使用安全 Rust，仅通过 FFI 声明调用链接入口 `main`。
- 第三方依赖以源码形式 vendored 在 `vendor/`，构建离线进行。
- 面向 QEMU `virt` 平台，支持 riscv64 与 loongarch64。

## 组件划分

| 组件 | 类型 | 职责 |
| --- | --- | --- |
| `ostd/` | `no_std` 库 | 操作系统标准库：包含 `alloc`、`console`、`dma`、`hal`、`mmio`、`panic` 模块；提供启动入口、硬件平台抽象、串口输出、关机、panic handler，以及全部 `unsafe` 封装 |
| `virtio/` | `no_std` 库 | virtio 传输、队列与块设备驱动，包含已验证的队列布局、请求校验与块设备状态机 |
| `kernel/` | `no_std` 二进制 | 内核主体：安全 Rust 实现，入口 `kernel_main` |
| `tests/` | `no_std` 库（`sparkle-tests`） | 集成测试：页分配器自测、块设备正确性测试与 EXT4 smoke 测试，作为 `kernel` 的可选依赖，仅在 `selftest` feature 下链接 |
| `verified/` | workspace crate（`sparkle-verified`） | Verus 验证的基础原语，不参与 `make all` |
| `syscall-macros/` | 过程宏库（`sparkle-syscall-macros`） | 系统调用声明与分派代码生成：`#[syscall_api]` 与 `#[syscall(Name, Num)]` |

后续组件（内存管理、调度、进程、VFS、系统调用等）按 crate 拆分，保持边界清晰。

## 内核源码布局

- `kernel/src/main.rs`：声明 `fs`、`hal`、`kmain`、`mm`、`sync`、`syscall`、`task` 模块，并定义 `kernel_main`：依次调用 `mm::init()`、链接进来的 `main`，最后调用 `hal::exit(0)`，返回类型为 `!`。
- `kernel/src/kmain.rs`：定义链接入口 `main`；仅在 `selftest` feature 下调用 `sparkle_tests`（先调用 `run_page_allocator`，再在启用 `block-correctness` 时调用 `run_block_correctness`，否则调用 `run_ext4_smoke`）；未启用 `selftest` 时为空函数。
- `kernel/src/fs/`：`ext4.rs` 将 virtio 块设备适配为 `ext4_view::Ext4Read`，挂载只读 `ext4-view` 文件系统；仅在 `selftest` 且未启用 `block-correctness` 时编译。
- `kernel/src/mm/`：将 `ostd::alloc::KernelAllocator` 注册为 `#[global_allocator]`，`init()` 先初始化 `ostd` 堆，再用 `hal::ram_range()` 返回的区间初始化物理页分配器。
- `kernel/src/hal/`、`sync/`、`task/`、`syscall/`：内核侧平台适配（导出 `ostd::hal::exit` 与 `ostd::hal::ram_range`）、同步原语、任务与系统调用模块。
- `kernel/src/fs/`、`mm/`、`task/`、`hal/`、`sync/`、`syscall/` 各自包含 `api.rs`，作为该子系统的系统调用 API 模块；`task::api` 当前注册 `GetPid = 172`，返回 0，其余 API 模块为空。

## 系统调用基础设施

- `syscall-macros/` 提供过程宏：`#[syscall_api]` 标注内联模块，`#[syscall(Name, Num)]` 标注模块内的处理函数。
- 宏为模块生成模块内 `enum Syscall { Name = Num, ... }` 与 `pub fn dispatch(num: u16, args: &SyscallArgs) -> Option<SyscallResult>`；分派通过编译期生成的 `match` 完成，不依赖链接段。
- 宏校验同一模块内的 syscall 名与编号唯一；无处理函数的模块生成空 `enum Syscall {}` 与始终返回 `None` 的 `dispatch`。
- `kernel/src/syscall/mod.rs` 定义 `SyscallArgs`、`SyscallResult`、`ENOSYS`，提供按 `fs/mm/task/hal/sync/syscall` 顺序查询各子系统 `api::dispatch` 的中央 `dispatch`，并重导出两个宏。
- 用户态系统调用入口尚未实现。

## 硬件抽象层

`ostd/src/hal/` 集中所有硬件平台代码：

- `mod.rs`：按目标架构导出统一接口。
- `riscv64.rs`、`loongarch64.rs`：各架构实现，包含启动入口 `_start`、UART 串口输出、关机、内存屏障（`fence`）、平台内存映射（`virtio_mmio_slots`、`pci_ecam`、`pci_mmio_window`）与物理内存区间 `ram_range()`。
- `host.rs`：非裸机目标的主机回退实现，`ram_range()` 返回空区间 `(0, 0)`。
- `linker/<arch>.ld`：各架构链接脚本。

各架构的 `ram_range()` 提供保守的可用物理内存区间：riscv64 为 `0x81000000..0x82000000`，loongarch64 为 `0x01000000..0x02000000`。

内存屏障由 `hal` 提供。

## 启动流程

内核入口符号为 `_start`，由 `ostd/src/hal/` 中各架构模块的 `global_asm!` 定义：

1. 设置栈指针为链接脚本定义的 `__stack_top`（64 KiB 栈）。
2. 清零 `.bss`（`__bss_start` 至 `__bss_end`）。
3. 调用 `kernel_main`。
4. 若 `kernel_main` 异常返回，则进入 `halt` 循环（riscv64 为 `wfi` 循环，loongarch64 为 `idle 0` 循环）；这是防御性兜底。

`kernel_main` 返回类型为 `!`，正常流程不会返回：它先调用 `mm::init()` 初始化堆，再调用链接进来的 `main`，`main` 返回后调用 `hal::exit(0)` 主动关机。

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
- 物理页分配器：`ostd::mm` 封装 `buddy_system_allocator` 的 `LockedFrameAllocator<33>`（启用 `alloc` feature），`PAGE_SIZE = 4096`；`init(start, end)` 以页帧为单位加入区间，`alloc_pages(count)` 分配连续页，`free_pages(addr, count)` 归还页。`init` 忽略空区间或重复初始化。
- 文件系统：只读挂载 `ext4-view` 1.0.0，经 `kernel/src/fs/ext4.rs` 适配 virtio 块设备。
- 尚未实现虚拟内存管理与用户态地址空间。

## 当前状态

- 已完成：双架构最小内核启动、串口输出、主动关机、堆分配器、物理页分配器、系统调用声明与分派框架、virtio 块设备驱动、只读 EXT4 挂载、页分配器自测、块设备正确性与 EXT4 smoke 测试、Verus 验证流程。
- 当前阶段目标与子里程碑见 `ROADMAP.md`。
