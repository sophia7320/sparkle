# AGENTS.md — sparkle

## 项目定位

sparkle 是一个用 Rust 编写的类 Linux 操作系统，面向操作系统大赛与 QEMU 平台。目标：

- 现代、高性能的内核实现；
- 严格的安全保证，最小化 `unsafe` 代码并集中隔离；
- 遵循 POSIX 语义，兼容 Linux 系统调用，能够运行 BusyBox；
- 支持 `riscv64` 与 `loongarch64` 架构，在 QEMU 上启动和运行；
- 对关键组件使用 Verus 做形式化验证。

## 架构约束

采用框内核（framekernel）架构：

- `ostd/`：操作系统标准库。封装启动流程、体系结构相关代码、底层硬件访问以及全部 `unsafe` 代码，并向上提供安全接口。
- `kernel/`：内核主体。使用安全 Rust 编写，只通过 `ostd` 的安全接口访问硬件与底层资源。
- 内存管理、调度、进程、VFS、系统调用等组件按 crate 拆分，保持边界清晰。

`unsafe` 只允许出现在 `ostd` 中。`kernel` 及后续组件不得直接使用 `unsafe`；确需底层能力时，在 `ostd` 中封装后再暴露安全接口。

## 形式化验证

- 使用 Verus 验证关键算法与不变量，例如内存分配器、页表与地址空间、权限隔离、引用计数、锁与并发协议。
- 验证代码位于 `verified/` crate，使用 `verus!` 宏编写，`#![no_std]`，依赖 `vstd`（`default-features = false`）。
- 验证代码与可执行代码是同一份实现：`verified/` 既是 Verus 的验证对象，也作为普通 Rust 依赖被 `kernel/` 编译进内核，不维护独立的验证模型。
- `verified/Cargo.toml` 中的 `vstd` 版本必须与本机安装的 Verus 版本一致。
- 新增需要证明的内核算法或安全不变量时，优先放入 `verified/` 并给出 `requires` / `ensures` 规格。
- 验证入口：`make verify`（调用 `cargo verus verify -p sparkle-verified`）。

## 目标平台

| 架构 | Rust target | QEMU 机器 | 加载地址 | 引导方式 |
| --- | --- | --- | --- | --- |
| riscv64 | `riscv64gc-unknown-none-elf` | `virt` | `0x80200000` | OpenSBI |
| loongarch64 | `loongarch64-unknown-none` | `virt` | `0x200000` | QEMU 直接加载 ELF |

## 目录结构

```
sparkle/
├── Cargo.toml              # workspace
├── Makefile                # 构建与 QEMU 运行入口
├── verified/               # Verus 验证的 no_std 基础原语（同一份代码编入内核）
│   └── src/lib.rs          # 页对齐等已验证函数
├── ostd/                   # 操作系统标准库（全部 unsafe 所在处）
│   └── src/
│       ├── arch/           # riscv64 / loongarch64 启动、串口、关机
│       ├── console.rs      # print!/println!
│       └── panic.rs        # panic handler
└── kernel/                 # 内核主体（安全 Rust）
    ├── build.rs            # 按架构注入链接脚本
    ├── linker/             # 各架构链接脚本
    └── src/main.rs         # 内核入口 kernel_main
```

## 构建与运行

```sh
make build              # 构建 riscv64 与 loongarch64 内核
make verify             # 使用 Verus 验证 verified/ crate
make run-riscv64        # 在 QEMU 上运行 riscv64 内核
make run-loongarch64    # 在 QEMU 上运行 loongarch64 内核
make clean
```

内核为 `no_std`、`no_main`，入口符号为 `_start`（位于 `ostd` 的 `global_asm!`），完成栈设置与 `.bss` 清零后调用 `kernel_main`。

## 开发约定

- `ostd` 之外禁止引入 `unsafe`；新增底层能力先在 `ostd` 内封装并评审。
- 依赖必须适配 `no_std` 与目标架构，不引入无法验证或不必要的依赖。
- 用户态 ABI 与系统调用以 Linux 兼容为目标，保持 POSIX 语义。
- 涉及启动路径的改动必须实际在 QEMU 上验证两个架构。
- 修改 `verified/` 后必须运行 `make verify`，再运行 `make build` 确认内核仍可构建。
- 不扩大当前任务范围；文档采用声明式写法，只描述当前事实、设计与约束。
