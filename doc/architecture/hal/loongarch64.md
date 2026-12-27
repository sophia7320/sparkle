# loongarch64 平台

[架构总览](../README.md) / [HAL](README.md) / loongarch64

## 启动与平台

- **入口**：`ostd/src/hal/loongarch64/mod.rs` 的 `global_asm!` `_start` 设置栈为 `__stack_top`、清零 `.bss`，配置 DMW0 直接映射低 PLV0 物理 identity 区域、`STLBPS.PS = 12`、四级 9-bit 页表 `PWCL/PWCH`、TLB refill CSR `0x88`、trap 入口 CSR `0xc`、trap 栈 CSR `0x30`、`ECFG/PRMD/EUEN/CRMD` 后调用 `kernel_main`；异常返回时进入 `idle 0` 循环。
- **运行环境**：QEMU `virt`，加载地址 `0x200000`，QEMU 直接加载 ELF。
- **串口**：16550 MMIO `0x1fe001e0`。
- **关机**：ACPI GED sleep-control 寄存器 `0x100e001c` 写入 `(5 << 2) | 0x20`（S5）。
- **待机**：`spin_loop`。
- **时间**：`rdtime.d` 与 `cpucfg` 报告的计时频率换算；频率首次读取后缓存。
- **屏障/TLB**：`fence` 使用 `dbar 0`；`flush_tlb` 执行 `dbar 0`、`invtlb 0x0`、`dbar 0`。

## 中断与 supervisor timer

- timer 通过 `ECFG`（CSR `0x4`）`IM.TIMER` 使能与一次性 `TCFG`（CSR `0x41`）编程。
- `acknowledge_timer_interrupt` 清 `TCFG` 并写 `TICLR`（CSR `0x44`）；`set_next_timer_after_us` 写 `TCFG = ticks | TCFG_EN`。
- `TrapFrame::is_timer_interrupt` 识别 `cause() == 0` 且 `estat` bit 11 置位。
- trap 入口 `__sparkle_user_trap_entry` 在 32 KiB trap 栈上保存现场；`switch_root` 写 PGDH/PGDL 并执行 `invtlb`/`dbar`；`enter_user_root` 写 PGDH/PGDL、清寄存器后 `ertn`。
- 用户页表不复制内核 identity 映射；内核通过启动期 DMW0 直接映射访问低 PLV0 物理 identity 区域。

## 内存图与地址空间

- `ram_range()` 为 `0x04000000 .. min(0x04000000 + FRAME_POOL_BYTES, 0x10000000)`（后续地址为 MMIO）。
- `kernel_identity_range()` 为 `0x00200000 .. max(0x06000000, min(0x04000000 + FRAME_POOL_BYTES, 0x10000000))`。
- `mmio_identity_range()` 为 `0x10000000 .. 0x80000000`。
- 用户地址空间：四级页表、4 KiB 页，`USER_VA_LIMIT = 1 << 47`。
- TLB refill 汇编 `__sparkle_user_tlb_refill` 使用 `lddir`/`ldpte`/`tlbfill`。
- `TrapFrame` 保存 32 个寄存器和 `era/prmd/estat/badv`，写故障检测页无效存储（PIS）与页修改异常（PME）。
- 页表后端实现见 `ostd/src/hal/loongarch64/paging.rs` 与 [paging 接口](../../interface/ostd/hal/paging.md)。

## 信号帧与 trampoline

- `rt_sigframe`：128 字节 `siginfo_t` + 448 字节 `ucontext`，共 576 字节；`RT_SIGFRAME_UC_OFFSET = 128`。
- 恢复 `sc_regs`/`sc_pc`/屏蔽字/altstack；解码拒绝不支持的扩展标志位（仅接受地址错误位 30/31）。
- trampoline 指令为 `ori a7, zero, 139; syscall 0`（`SIGRETURN_TRAMPOLINE_BYTES`）。

## 设备与常量

- `virtio_mmio_slots()` 返回空；块与网络设备经 PCI 探测。
- `pci_ecam()` 为 `0x20000000`（长度 `0x08000000`），`pci_mmio_window()` 为 `0x40000000`（长度 `0x40000000`）。
- `ELF_MACHINE = 258`，`ARCH_NAME = "loongarch64"`，`CLONE_TLS_ARG = 4`，`CLONE_CHILD_TID_ARG = 3`。

## 相关接口

- [ostd/hal/loongarch64.md](../../interface/ostd/hal/loongarch64.md)
- [ostd/hal/paging.md](../../interface/ostd/hal/paging.md)
- [启动流程](../boot.md)
- [内存地址空间](../memory/address_space.md)
