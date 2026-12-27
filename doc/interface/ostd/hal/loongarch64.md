# `ostd::hal::loongarch64`

源码：`ostd/src/hal/loongarch64/mod.rs`、`trap.rs`、`signal.rs`、`paging.rs`（页表编码见 `paging.md`）。

loongarch64（`loongarch64-unknown-none`，QEMU `virt`，直接加载 ELF，加载地址 `0x200000`）的 HAL 实现。

## 平台常量

```rust
pub const USER_MODE_SUPPORTED: bool = true;
pub const CLONE_TLS_ARG: usize = 4;
pub const CLONE_CHILD_TID_ARG: usize = 3;
pub const ELF_MACHINE: u16 = 258;
pub const ARCH_NAME: &str = "loongarch64";
pub const USER_VA_LIMIT: usize = 1 << 47; // 48 位 VA 低半区
pub const USER_STACK_TOP: UserAddr = UserAddr::from_usize(0x0000_0000_7fff_f000);
pub const USER_STACK_PAGES: usize = 256;
pub const USER_STACK_INITIAL_OFFSET: usize = 16;

pub const RT_SIGFRAME_SIZE: usize = 576;
pub const RT_SIGFRAME_UC_OFFSET: usize = 128;
pub const SIGRETURN_TRAMPOLINE_VA: UserAddr = UserAddr::from_usize(0x0000_003f_ffff_f000);
pub const SIGRETURN_TRAMPOLINE_BYTES: &[u8] = &[0x0b, 0x2c, 0x82, 0x03, 0x00, 0x00, 0x2b, 0x00];
```

- `CLONE_TLS_ARG`/`CLONE_CHILD_TID_ARG` 与 riscv64 相反：LoongArch ABI 的 `clone` 参数顺序不同。
- 初始用户栈范围：`USER_STACK_TOP - USER_STACK_PAGES * PAGE_SIZE .. USER_STACK_TOP`，初始 `sp = USER_STACK_TOP - USER_STACK_INITIAL_OFFSET`。

## 启动与 trap 入口

`global_asm!` 定义 `.text.entry` 符号 `_start`：
- 设置 `sp = __stack_top`，清零 `[__bss_start, __bss_end)`。
- `DMW0 = 0x11`（低 PLV0 物理 identity 窗口，覆盖内核代码/栈/页表/RAM/MMIO；用户 PLV3 访问经 `PGDL`）。
- `STLBPS.PS = 12`（4 KiB 基页）；`PWCL=0x13e4d52c`、`PWCH=0x267`（四级 9-bit 页表）。
- `TLBRENTRY = __sparkle_user_tlb_refill`（CSR 0x88）、`EENTRY = __sparkle_user_trap_entry`（CSR 0xc）、`SAV0 = __sparkle_trap_stack_top`（CSR 0x30）。
- `CRMD = 0xb0`（PLV0、PG=1、DA=0、cached、IE=0），`EUN.FPE = 1` 允许用户基础浮点指令。
- 调用 `kernel_main`，返回后循环 `idle`。

`__sparkle_user_trap_entry` 在 trap 栈上分配 288 字节帧，保存通用寄存器 r0..r31 及 `ERA`、`PRMD`、`ESTAT`、`BADV`，调用 `__sparkle_trap_rust(&mut TrapFrame)`，恢复后 `ertn`。`__sparkle_user_tlb_refill` 通过 `lddir`/`ldpte`/`tlbfill` 完成硬件 TLB 重填。

```rust
pub fn switch_root(root_phys_addr: PhysAddr);
pub fn enter_user_root(root_phys_addr: PhysAddr, entry: UserAddr, stack_top: UserAddr) -> !;
```

- `switch_root`：把 `PGDL`/`PGDH`（CSR 0x19/0x1a）均设为根页表物理地址并 `flush_tlb()`（`dbar 0; invtlb 0x0; dbar 0`）。
- `enter_user_root`：调用汇编 `__sparkle_enter_user_root`，安装 `PGDL`/`PGDH`、trap 栈，刷新 TLB/i-cache，置 `ERA = entry`、`PRMD = 7`（PLV3 + PIE），清空通用寄存器，`sp = stack_top`，`ertn` 进入 U-mode，不返回。
- `TrapFrame` 方法与字段见 `mod.md`。loongarch64 字段：`regs: [usize; 32]`（r0–r31）、`era`、`prmd`、`estat`、`badv`；`#[derive(Clone, Copy, Default)]`。
- 寄存器编号：`ra=r1`、`tp=r2`、`sp=r3`、`a0..a5=r4..r9`、`a7=r11`；`is_syscall` 为 `estat` ECODE 位（`(estat >> 16) & 0x3f`）等于 `0x0b`；`is_write_page_fault` 为 ECODE `0x2`（PIS）或 `0x4`（PME）；`is_timer_interrupt` 为 `cause() == 0` 且 `estat` bit 11 置位。

## 信号帧编解码

布局为 128 字节 `siginfo_t` + 448 字节 `ucontext`（`RT_SIGFRAME_UC_OFFSET = 128`），共 576 字节；handler 参数：`a0` = 信号号、`a1` = 帧基址、`a2` = `ucontext`、`ra = SIGRETURN_TRAMPOLINE_VA`。不发出扩展 FPU/LSX/LASX 上下文或结束标记。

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
- 清零全部 576 字节输出。
- 写入 `siginfo_t`（signo/errno/code/pid 偏移 0/4/8/16；`pid` 为 `u32` 小端，对应 `si_pid`）。
- 写入 `uc_stack`（`UC+16`: sp/flags/size）与 `uc_sigmask`（`UC+40`）。
- 写入 `sc_pc`（`UC+176`）与 `sc_regs[1..31]`（`UC+184 + index*8`，即 `sc_regs[0]` 保持 0）；`sc_flags`（`UC+176+264`）保持 0。
- 返回 `Some([u8; 576])`。

`decode_rt_sigframe`：
- 检查 `sc_flags & !(SC_ADDRERR_RD | SC_ADDRERR_WR) == 0`，否则返回 `None`（仅接受地址错误标志位 30/31，拒绝 FP 使用位等不支持扩展状态）。
- 读取 PC、通用寄存器 r1..r31 并写入 `frame`（`set_sepc`/`set_reg`）；`set_reg` 失败返回 `None`。
- 返回 `SignalFrameState { mask, altstack }`；保留监督态 trap 返回状态。
- 编译期断言保证帧大小 16 字节对齐、`sc_regs`/`sc_flags` 不越界。

## 时间与定时器

```rust
pub fn current_time_us() -> u64;
pub fn current_time_ms() -> u64;
pub fn busy_wait_ms(ms: u64);
pub fn enable_timer_interrupt();
pub fn acknowledge_timer_interrupt();
pub fn set_next_timer_after_us(delta_us: u64);
```

- `read_time`：`rdtime.d` 读取稳定计数器；`timer_frequency_hz` 首次由 `cpucfg(4)` 基础频率与 `cpucfg(5)` 的 `mul`/`div` 计算并缓存到静态原子值，`mul`/`div` 为 0 时回退 `100_000_000` Hz，结果至少为 1。
- `current_time_us`：按频率把 ticks 换算为秒与微秒（饱和运算）；`current_time_ms = current_time_us() / 1_000`。
- `busy_wait_ms`：按频率计算每毫秒 tick（至少 1）并 `spin_loop` 忙等。
- `enable_timer_interrupt`：置 `ECFG`（CSR 0x4）bit 11（`ECFG_TIMER`）。
- `acknowledge_timer_interrupt`：清 `TCFG`（CSR 0x41）为 0 并写 `TICLR`（CSR 0x44）为 1 清除挂起状态；调用者随后须调用 `set_next_timer_after_us`。
- `set_next_timer_after_us`：将 `delta_us` 换算为 tick，限制到 `TCFG` 可编码最大值（bits 2..47），清除低 2 位并保持最小 4，然后写 `TCFG = ticks | TCFG_EN`（`TCFG_EN = 1`）。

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

- 串口：`UART0 = 0x1fe0_01e0`，轮询 LSR（偏移 5）bit 5 后写字节。
- `exit`：向 ACPI GED sleep-control 寄存器 `0x100e_001c` 写入 `SLEEP_CTL_VALUE = (5 << 2) | 0x20`（SLP_TYP=S5、SLP_EN）关机；随后落入 `halt()`；`code` 忽略。
- `halt`：`spin_loop` 死循环。
- `fence`：`dbar 0` + `compiler_fence(SeqCst)`。
- `flush_tlb`：`dbar 0; invtlb 0x0, $r0, $r0; dbar 0`（刷新全部本地 TLB）。
- `virtio_mmio_slots`：返回空切片（LoongArch 使用 PCI virtio 设备）。
- `ram_range`：`(0x0400_0000, min(0x0400_0000 + FRAME_POOL_BYTES, 0x1000_0000))`；低端 RAM 到 `0x1000_0000` 为止，后续为 MMIO，因此 256 MiB 配置下可用页池为 192 MiB。
- `kernel_identity_range`：`(0x0020_0000, max(0x0600_0000, min(0x0400_0000 + FRAME_POOL_BYTES, 0x1000_0000)))`；内核通过启动 DMW0 直接映射，`Arch` 使用默认 `map_kernel` 不建立页表项。
- `mmio_identity_range`：`(0x1000_0000, 0x8000_0000)`。
- `pci_ecam`：`Some((0x2000_0000, 0x0800_0000))`；`pci_mmio_window`：`Some((0x4000_0000, 0x4000_0000))`。

页表后端 `paging.rs`（`pub(crate) mod paging`）：导出 `pub(crate) struct Arch`（实现 `PagingArch`，`SUPPORTED = true`、`LEVELS = 4`），仅提供 PTE 编码函数；`map_kernel` 使用默认实现（返回 `true`），细节见 `paging.md`。

## `unsafe` 与信任边界

- 全部 `unsafe` 集中于 CSR 读写（`CRMD`、`PRMD`、`ERA`、`ESTAT`、`ECFG`、`TCFG`、`TICLR`、`PGDL`/`PGDH`、`DMW0`、`STLBPS`、`PWCL`/`PWCH`、`TLBRENTRY`、`EENTRY`、`SAV0`）、`rdtime.d`/`cpucfg`、串口与 ACPI GED MMIO、`dbar`/`invtlb`/`idle`、`ertn` 与汇编入口。
- 信任边界：ACPI GED 关机寄存器、UART MMIO、四级页表遍历与 TLB 重填、trap 栈与 `TrapFrame` ABI、启动期 `DMW0` 直映配置。

## 零成本

- 平台选择为编译期 `cfg`；寄存器/定时器访问为内联汇编；无运行时分发或额外分配。
