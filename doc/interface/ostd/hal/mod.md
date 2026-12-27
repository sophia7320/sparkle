# `ostd::hal`

源码：`ostd/src/hal/mod.rs`、`ostd/src/hal/signal.rs`。

硬件抽象层入口：按目标架构在编译期选择平台实现，统一导出启动/串口/关机/时间/屏障/内存图/信号帧编解码与 `TrapFrame`。平台相关代码与全部 `unsafe` 位于本模块。

## 平台选择

```rust
pub const PAGE_SIZE: usize = ax_memory_addr::PAGE_SIZE_4K; // 4096

/// 物理帧池大小（MiB），由编译期环境变量 SPARKLE_FRAME_POOL_MB 配置（Makefile 默认 256；未设置时 build.rs/源码回退 128）。
pub const FRAME_POOL_MB: usize = ...;
/// 物理帧池大小（字节）。
pub const FRAME_POOL_BYTES: usize = FRAME_POOL_MB * 1024 * 1024;

#[cfg(target_arch = "riscv64")] pub(crate) mod riscv64;
#[cfg(target_arch = "loongarch64")] pub(crate) mod loongarch64;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))] pub(crate) mod host;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))] pub(crate) mod paging_stub;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))] pub(crate) mod trap_stub;

pub(crate) use platform::paging;
pub(crate) use platform::{enter_user_root, switch_root};
```

- `platform` 为私有别名：`riscv64`（`riscv64`）、`loongarch64`（`loongarch64`）、`host`（其它目标）。
- `host` 使用 `trap_stub` 提供同签名回退，并用 `paging_stub` 提供 `SUPPORTED = false` 的 `PagingArch` 后端；从不用于裸机目标。
- `paging` 指向当前平台的页表编码后端模块，导出 `pub(crate) struct Arch` 实现 `crate::mm::PagingArch`（`ostd::mm` 的 crate 内部重导出，trait 定义于 `mm/address_space/paging.rs`，见 `paging.md`）；`PageTable`/`RootPageNumber` 由 `ostd::mm` 统一重导出，不从本模块导出。`enter_user_root`/`switch_root` 供 `ostd::task`、`AddressSpace::activate` 调用。

## 平台公共导出

`mod signal;` 为私有，重导出 `SignalAltStack`、`SignalFrameState`、`SignalInfo`。其余由 `pub use platform::{...}` 统一导出，签名为：

```rust
pub const USER_MODE_SUPPORTED: bool;
pub const CLONE_TLS_ARG: usize;
pub const CLONE_CHILD_TID_ARG: usize;
pub const ELF_MACHINE: u16;
pub const ARCH_NAME: &str;
pub const USER_VA_LIMIT: usize;
pub const USER_STACK_TOP: UserAddr;
pub const USER_STACK_PAGES: usize;
pub const USER_STACK_INITIAL_OFFSET: usize;

pub const RT_SIGFRAME_SIZE: usize;
pub const RT_SIGFRAME_UC_OFFSET: usize;
pub const SIGRETURN_TRAMPOLINE_VA: UserAddr;
pub const SIGRETURN_TRAMPOLINE_BYTES: &[u8];

pub fn console_write(s: &str);
pub fn console_write_bytes(bytes: &[u8]);
pub fn exit(code: i32) -> !;
pub fn halt() -> !;
pub fn fence();
pub fn flush_tlb();

pub fn current_time_us() -> u64;
pub fn current_time_ms() -> u64;
pub fn busy_wait_ms(ms: u64);
pub fn enable_timer_interrupt();
pub fn acknowledge_timer_interrupt();
pub fn set_next_timer_after_us(delta_us: u64);

pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)];
pub fn ram_range() -> (PhysAddr, PhysAddr);
pub fn kernel_identity_range() -> (PhysAddr, PhysAddr);
pub fn mmio_identity_range() -> (PhysAddr, PhysAddr);
pub fn pci_ecam() -> Option<(PhysAddr, usize)>;
pub fn pci_mmio_window() -> Option<(PhysAddr, usize)>;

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

各架构具体取值与行为见 `riscv64.md`、`loongarch64.md`、`host.md`。

## 信号帧数据结构

源码：`ostd/src/hal/signal.rs`。架构无关，用于 `encode_rt_sigframe`/`decode_rt_sigframe` 的参数与返回值；两个架构的编码器均把 `SignalInfo` 写入 `siginfo_t`：`signo`/`errno`/`code` 位于偏移 0/4/8，`pid` 位于偏移 16（`u32 LE`，对应 `si_pid`）。

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalInfo {
    pub signo: i32, // si_signo
    pub errno: i32, // si_errno
    pub code: i32,  // si_code
    pub pid: u32,   // si_pid（发送方 tgid）
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalAltStack {
    pub sp: usize,   // ss_sp
    pub flags: i32,  // ss_flags
    pub size: usize, // ss_size
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalFrameState {
    pub mask: u64,                 // uc_sigmask
    pub altstack: SignalAltStack,  // uc_stack
}
```

## `TrapFrame`

源码：`ostd/src/hal/{riscv64,loongarch64}/trap.rs`、`ostd/src/hal/trap_stub.rs`。

用户寄存器上下文，布局与字段偏移是汇编 trap 入口与内核 Rust trap 策略之间的 ABI；全部字段私有，`#[repr(C)]`。

- riscv64：`#[derive(Clone, Copy)] struct TrapFrame { regs: [usize; 32], sepc, sstatus, scause, stval }`。
- loongarch64：`#[derive(Clone, Copy, Default)] struct TrapFrame { regs: [usize; 32], era, prmd, estat, badv }`。
- host/stub：`#[derive(Clone, Copy, Default)] pub struct TrapFrame;`（空结构体）。

### 方法

以下方法在三个平台实现上具有相同签名；stub 的行为列于 `host.md`。

```rust
pub fn is_syscall(&self) -> bool;
pub fn is_write_page_fault(&self) -> bool;
pub fn is_timer_interrupt(&self) -> bool;

pub fn syscall_number(&self) -> usize;
pub fn syscall_args(&self) -> [usize; 6];
pub fn set_syscall_return(&mut self, value: isize);

pub fn syscall_arg(&self, index: usize) -> Option<usize>;
pub fn set_syscall_arg(&mut self, index: usize, value: usize) -> bool;

pub fn reg(&self, index: usize) -> Option<usize>;
pub fn set_reg(&mut self, index: usize, value: usize) -> bool;

pub fn sp(&self) -> UserAddr;
pub fn set_sp(&mut self, sp: UserAddr);
pub fn ra(&self) -> UserAddr;
pub fn set_ra(&mut self, ra: UserAddr);
pub fn set_sepc(&mut self, pc: UserAddr);

pub fn set_user_interrupts_enabled(&mut self, enabled: bool);
pub fn advance_sepc(&mut self, bytes: usize);
pub fn rewind_sepc(&mut self, bytes: usize);
pub fn set_tls(&mut self, tls: usize);

pub fn fork_child(&self, new_sp: Option<UserAddr>) -> Self;
pub fn reset_user(&mut self, entry: UserAddr, stack_pointer: UserAddr);

pub fn cause(&self) -> usize;
pub fn sepc(&self) -> UserAddr;
pub fn stval(&self) -> UserAddr;
```

语义约定（两架构一致）：

- `is_syscall`：用户 `ecall`/`syscall 0` 触发的系统调用 trap。
- `is_write_page_fault`：写页故障（含 COW 写故障）。
- `is_timer_interrupt`：时钟中断 trap。
- `syscall_number`/`syscall_args`：取系统调用号与 6 个参数（`a0`..`a5`）；`set_syscall_return` 写入 `a0`。
- `syscall_arg`/`set_syscall_arg`：按索引 0..6 访问参数寄存器，越界返回 `None`/`false`。
- 信号编码使用 `SignalInfo { signo, errno, code, pid }`，`pid` 写入 `siginfo_t` 偏移 16（`si_pid`）。
- `reg`/`set_reg`：访问 32 个通用寄存器；`reg(0)` 返回 0 槽内容，`set_reg(0, _)` 恒返回 `false`（不修改零寄存器/保留槽），索引越界返回 `None`/`false`。
- `sp`/`set_sp`、`ra`/`set_ra`：读写保存的用户栈指针与返回地址；`set_sepc` 替换用户 PC（`sepc`/`era`）。
- `set_user_interrupts_enabled`：设置返回用户态后的中断使能位（riscv64 `sstatus.SPIE`，loongarch64 `prmd.PIE`）。
- `advance_sepc`/`rewind_sepc`：以 wrapping 算术推进/回退用户 PC（系统调用返回时前进指令长度）。
- `set_tls`：写入 TLS 寄存器（riscv64 `tp`/x4，loongarch64 `tp`/r2）。
- `fork_child(new_sp)`：复制 trap 帧，将子进程 `a0` 清零；`Some(sp)` 时替换子进程栈指针。父帧 PC 已由调用者推进到系统调用之后。
- `reset_user(entry, stack_pointer)`：清零全部通用寄存器并设置栈指针与入口 PC，重置 trap 状态；loongarch64 同时置 `prmd = 0b111`（PLV=3, PIE=1）。
- `cause`：原始 trap 原因码（riscv64 `scause`，loongarch64 `estat` ECODE 位）；`sepc`/`stval`：用户 PC 与 trap 附加地址。

## 信任边界与 `unsafe`

- 汇编 trap 入口保存/恢复的寄存器集合与 `TrapFrame` 字段偏移必须一致；`TrapFrame` 布局变更会破坏 ABI。
- CSR 读写、MMIO、`ecall`/`syscall`、`sret`/`ertn`、TLB 刷新指令与 linker 脚本符号（`_start`、`__stack_top`、`__bss_start`、`__bss_end`、trap 栈）均以 `unsafe` 封装在本层。
- 中断/异常入口使用独立 32 KiB `.bss.trap_stack`；用户栈与内核 trap 栈切换由汇编完成。
- 硬件定时器频率、SBI/ACPI 关机接口与 PCI/MMIO 平台地址来自 QEMU `virt` 平台约定。

## 零成本

- 平台选择为编译期 `cfg` 静态分派，无虚函数表/运行时查找。
- `TrapFrame` 访问为直接字段读写；`console_write`、`fence`、`flush_tlb` 等直接内联单条指令或串口循环。
