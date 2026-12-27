# `ostd::hal::riscv64`

源码：`ostd/src/hal/riscv64/mod.rs`、`trap.rs`、`signal.rs`、`paging.rs`（页表编码见 `paging.md`）。

riscv64（`riscv64gc-unknown-none-elf`，QEMU `virt`，OpenSBI，加载地址 `0x8020_0000`）的 HAL 实现。

## 平台常量

```rust
pub const USER_MODE_SUPPORTED: bool = true;
pub const CLONE_TLS_ARG: usize = 3;       // clone TLS 参数下标（RISC-V ABI 顺序）
pub const CLONE_CHILD_TID_ARG: usize = 4; // clone 子 TID 参数下标
pub const ELF_MACHINE: u16 = 243;
pub const ARCH_NAME: &str = "riscv64";
pub const USER_VA_LIMIT: usize = 1 << 39; // Sv39
pub const USER_STACK_TOP: UserAddr = UserAddr::from_usize(0x0000_0000_7fff_f000);
pub const USER_STACK_PAGES: usize = 256;
pub const USER_STACK_INITIAL_OFFSET: usize = 16;

pub const RT_SIGFRAME_SIZE: usize = 1088;
pub const RT_SIGFRAME_UC_OFFSET: usize = 128;
pub const SIGRETURN_TRAMPOLINE_VA: UserAddr = UserAddr::from_usize(0x0000_003f_ffff_f000);
pub const SIGRETURN_TRAMPOLINE_BYTES: &[u8] = &[0x93, 0x08, 0xb0, 0x08, 0x73, 0x00, 0x00, 0x00];
```

- 初始用户栈范围：`USER_STACK_TOP - USER_STACK_PAGES * PAGE_SIZE .. USER_STACK_TOP`，初始 `sp = USER_STACK_TOP - USER_STACK_INITIAL_OFFSET`。

## 启动与 trap 入口

- `global_asm!` 定义 `.text.entry` 符号 `_start`：装载 `sp = __stack_top`，清零 `[__bss_start, __bss_end)`，跳转 `kernel_main`，返回后循环 `wfi`。
- `global_asm!` 定义 `__sparkle_user_trap_entry`：保存 `TrapFrame`（`regs[0..32]`、`sepc`、`sstatus`、`scause`、`stval`）到 `.bss.trap_stack` 上的 32 KiB 栈，调用 `__sparkle_trap_rust(&mut TrapFrame)`，恢复后执行 `sret`。
- 用户态进入时 `sstatus` 清除 `SIE|SPP|SUM` 并置 `SPIE`；`stvec` 指向 trap 入口；`sscratch` 指向 trap 栈顶；`satp` 写入 Sv39 根页表；`sret` 进入 U-mode。

```rust
pub fn switch_root(root_phys_addr: PhysAddr);
pub fn enter_user_root(root_phys_addr: PhysAddr, entry: UserAddr, stack_top: UserAddr) -> !;
```

- `switch_root`：写入 `satp = (8 << 60) | (root >> 12)`（Sv39）并执行 `sfence.vma`，不进入用户态。
- `enter_user_root`：安装 trap 入口与 trap 栈、写 `satp`/`sfence.vma`、`sepc = entry`、`sstatus` 配置、`sp = stack_top`，`sret` 进入 U-mode，不返回。
- `TrapFrame` 方法与字段见 `mod.md`。riscv64 字段：`regs: [usize; 32]`（x0–x31）、`sepc`、`sstatus`、`scause`、`stval`；`#[derive(Clone, Copy)]`，无 `Default`。
- 寄存器编号：`ra=x1`、`sp=x2`、`tp=x4`、`a0..a5=x10..x15`、`a7=x17`；`is_syscall` 为 `scause == 8`；`is_write_page_fault` 为 `scause == 15`；`is_timer_interrupt` 为中断位（bit 63）+ code 5。

## 信号帧编解码

布局为 128 字节 `siginfo_t` + 960 字节 `ucontext`（`RT_SIGFRAME_UC_OFFSET = 128`），用户栈上 16 字节对齐；handler 参数：`a0` = 信号号、`a1` = 帧基址、`a2` = `ucontext`（`a1 + 128`）、`ra = SIGRETURN_TRAMPOLINE_VA`。

```rust
pub fn encode_rt_sigframe(
    frame: &TrapFrame,
    info: SignalInfo,
    mask: u64,
    altstack: SignalAltStack,
) -> Option<[u8; RT_SIGFRAME_SIZE]>;

pub fn decode_rt_sigframe(
    bytes: &[u8; RT_SIGFRAME_SIZE],
    frame: &mut TrapFrame,
) -> Option<SignalFrameState>;
```

`encode_rt_sigframe`：
- 清零全部 1088 字节输出（包括 FP 扩展区）。
- 写入 `siginfo_t`：`signo`/`errno`/`code`/`pid`（偏移 0/4/8/16；`pid` 为 `u32` 小端，对应 `si_pid`）。
- 写入 `ucontext.uc_stack`（偏移 `UC+16`: sp/u32 flags/size）与 `uc_sigmask`（`UC+40`）。
- 写入 `mcontext`：`sepc` 于偏移 `UC+176`（即 `uc_mcontext.gregs[0]`/pc 槽），通用寄存器 x1..x31 依次写入 `UC+176+index*8`。
- 返回 `Some([u8; 1088])`；寄存器索引有效，实际不会返回 `None`。

`decode_rt_sigframe`：
- 检查 FP 扩展头（偏移 `MCONTEXT_FPREGS_OFFSET+516` 与 `+520`）必须均为 0，否则返回 `None`（不支持 FP 扩展状态）。
- 读取 PC 并 `set_sepc`，恢复 x1..x31；若 `set_reg` 失败返回 `None`。
- 读取并返回 `SignalFrameState { mask, altstack }`；不修改 `sstatus` 等监督态 trap 返回状态。
- 其余越界读取辅助函数返回 `None`。

## 时间与定时器

```rust
pub fn current_time_us() -> u64;
pub fn current_time_ms() -> u64;
pub fn busy_wait_ms(ms: u64);
pub fn enable_timer_interrupt();
pub fn acknowledge_timer_interrupt();
pub fn set_next_timer_after_us(delta_us: u64);
```

- 时基 `TIMEBASE_HZ = 10_000_000`；`current_time_us = 1_000_000 + rdtime() / (TIMEBASE_HZ / 1_000_000)`（相对任意内核 epoch，启动加 1 秒偏移）；`current_time_ms = current_time_us() / 1_000`。
- `busy_wait_ms`：以 `rdtime` 计算截止 tick 并 `spin_loop` 忙等。
- `enable_timer_interrupt`：设置 `sie.STIE`（bit 5）。
- `acknowledge_timer_interrupt`：通过 SBI TIME 扩展 `set_timer(u64::MAX)` 解除定时器；调用者随后须调用 `set_next_timer_after_us` 设置下一个截止时间。
- `set_next_timer_after_us`：将 `delta_us` 换算为 tick（至少 1）并调用 SBI TIME `set_timer(now + ticks)`。

## 输出、关机、屏障与平台内存图

```rust
pub fn console_write(s: &str);
pub fn console_write_bytes(bytes: &[u8]);
pub fn exit(code: i32) -> !;
pub fn halt() -> !;
pub fn fence();
pub fn flush_tlb();
pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)];
pub fn ram_range() -> (PhysAddr, PhysAddr);
pub fn kernel_identity_range() -> (PhysAddr, PhysAddr);
pub fn mmio_identity_range() -> (PhysAddr, PhysAddr);
pub fn pci_ecam() -> Option<(PhysAddr, usize)>;
pub fn pci_mmio_window() -> Option<(PhysAddr, usize)>;
```

- 串口：`UART0 = 0x1000_0000`，轮询 LSR（偏移 5）TX 空位 bit 5（`0x20`）后写字节。
- `exit`：通过 SBI SRST 扩展（`a7 = 0x5352_5354`，`a6 = 0`）`ecall` 请求关机；返回时落入 `halt()`；`code` 忽略。
- `halt`：循环执行 `wfi`。
- `fence`：`fence` 指令 + `compiler_fence(SeqCst)`。
- `flush_tlb`：`sfence.vma`（刷新本地非全局 TLB）。
- `virtio_mmio_slots`：8 个槽 `(0x1000_1000 + i * 0x1000, 0x1000)`（`i = 0..8`）。
- `ram_range`：`(0x8400_0000, 0x8400_0000 + FRAME_POOL_BYTES)`。
- `kernel_identity_range`：`(0x8000_0000, max(0x9000_0000, 0x8400_0000 + FRAME_POOL_BYTES))` 向上按 2 MiB 对齐，覆盖内核与完整配置的 frame pool；由 `paging.rs` 的 `Arch::map_kernel` 在 `AddressSpace::new` 中以 2 MiB 页 identity map。
- `mmio_identity_range`：`(0x1000_0000, 0x1001_0000)`，由 `Arch::map_kernel` 以 4 KiB 页 identity map。
- `pci_ecam`、`pci_mmio_window`：均返回 `None`。

页表后端 `paging.rs`（`pub(crate) mod paging`）：导出 `pub(crate) struct Arch`（实现 `PagingArch`，`SUPPORTED = true`、`LEVELS = 3`）与 `pub(crate) const SATP_MODE_SV39 = 8`；编码与 `map_kernel` 细节见 `paging.md`。

## `unsafe` 与信任边界

- 全部 `unsafe` 集中于 CSR 读写（`satp`、`sstatus`、`stvec`、`sscratch`、`sie`）、SBI `ecall`、串口 MMIO、`rdtime`、`fence`/`sfence.vma`/`wfi`、`sret` 与汇编 trap 入口。
- 信任边界：OpenSBI 关机/定时器服务、UART MMIO 行为、SV39 页表遍历、trap 栈与 `TrapFrame` ABI。

## 零成本

- 平台选择在编译期完成；寄存器访问为单条内联汇编；无运行时平台分发或额外分配。
