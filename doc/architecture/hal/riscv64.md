# riscv64 平台

[架构总览](../README.md) / [HAL](README.md) / riscv64

## 启动与平台

- **入口**：`ostd/src/hal/riscv64/mod.rs` 的 `global_asm!` `_start` 设置栈为 `__stack_top`、清零 `.bss`、调用 `kernel_main`；异常返回时进入 `wfi` 循环。
- **运行环境**：QEMU `virt`，加载地址 `0x80200000`，OpenSBI（`-bios default`）以 S-mode 启动。
- **串口**：16550 MMIO `0x10000000`。
- **关机**：SBI SRST `ecall`（EID `0x53525354`，`a6 = 0`）。
- **待机**：`wfi`。
- **时间**：`rdtime` 与 timebase 10 MHz，加 1 s 偏移换算微秒/毫秒。
- **屏障/TLB**：`fence`；`flush_tlb` 执行 `sfence.vma`。

## 中断与 supervisor timer

- timer 通过 SBI TIME 扩展 `set_timer` 编程。
- `enable_timer_interrupt` 置位 `sie.STIE`；`acknowledge_timer_interrupt` 写 `set_timer(u64::MAX)`；`set_next_timer_after_us` 写 `set_timer(now + ticks)`。
- `TrapFrame::is_timer_interrupt` 识别中断位与原因号 5。
- trap 入口在 32 KiB trap 栈上保存现场；`switch_root` 写 `satp` 并执行 `sfence.vma`；`enter_user_root` 安装 `stvec`、`sscratch`、`satp` 后 `sret`。

## 内存图与地址空间

- `ram_range()` 为 `0x84000000 .. 0x84000000 + FRAME_POOL_BYTES`。
- `kernel_identity_range()` 为 `0x80000000 .. max(0x90000000, 0x84000000 + FRAME_POOL_BYTES)`，向上按 2 MiB 对齐；`AddressSpace::new()` 通过 `PagingArch::map_kernel` 建立 2 MiB 大页 identity 映射。
- `mmio_identity_range()` 为 `0x10000000 .. 0x10010000`，使用 4 KiB 页。
- 用户地址空间：Sv39 三级页表、4 KiB 页，`USER_VA_LIMIT = 1 << 39`。
- `TrapFrame` 保存 32 个通用寄存器及 `sepc/sstatus/scause/stval`。
- 页表后端实现见 `ostd/src/hal/riscv64/paging.rs` 与 [paging 接口](../../interface/ostd/hal/paging.md)。

## 信号帧与 trampoline

- `rt_sigframe`：128 字节 `siginfo_t` + 960 字节 `ucontext`，共 1088 字节；`RT_SIGFRAME_UC_OFFSET = 128`。
- 编码通用寄存器与用户 PC，并清零 FP 扩展区；解码拒绝非零 FP 扩展头，恢复通用寄存器、PC、屏蔽字与 altstack。
- trampoline 指令为 `li a7, 139; ecall`（`SIGRETURN_TRAMPOLINE_BYTES`）。

## 设备与常量

- `virtio_mmio_slots()` 暴露 8 个槽位（`0x10001000` 起，每槽 `0x1000`）；块与网络设备优先经 virtio-mmio 探测。
- `pci_ecam()` 与 `pci_mmio_window()` 返回 `None`。
- `ELF_MACHINE = 243`，`ARCH_NAME = "riscv64"`，`CLONE_TLS_ARG = 3`，`CLONE_CHILD_TID_ARG = 4`。

## 相关接口

- [ostd/hal/riscv64.md](../../interface/ostd/hal/riscv64.md)
- [ostd/hal/paging.md](../../interface/ostd/hal/paging.md)
- [启动流程](../boot.md)
- [内存地址空间](../memory/address_space.md)
