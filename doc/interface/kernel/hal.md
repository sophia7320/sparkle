# `kernel::hal`

源文件：`hal/mod.rs`、`hal/api.rs`。

## 模块与导出

```rust
pub use ostd::hal::*;
pub mod api;
```

- `hal` 是 `ostd::hal` 平台接口的安全 facade；不新增包装函数，不包含 `unsafe`。所有按架构区分的实现位于 `ostd::hal`。
- `hal::api` 使用 `#[syscall_api]` 生成空的 `enum Syscall {}` 与恒返回 `None` 的 `dispatch(num: u16, args: &crate::syscall::SyscallArgs) -> Option<crate::syscall::SyscallResult>`，通过 `pub use handlers::*;` 导出；不注册任何系统调用。

## 转发面（当前 `ostd::hal` 公共项）

常量与类型：

```rust
pub const PAGE_SIZE: usize = 4096;
pub const FRAME_POOL_MB: usize;      // 编译期 SPARKLE_FRAME_POOL_MB，默认 128
pub const FRAME_POOL_BYTES: usize;   // FRAME_POOL_MB * 1024 * 1024
pub struct SignalInfo { pub signo: i32, pub errno: i32, pub code: i32 }
pub struct SignalAltStack { pub sp: usize, pub flags: i32, pub size: usize }
pub struct SignalFrameState { pub mask: u64, pub altstack: SignalAltStack }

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
pub struct TrapFrame; // 架构定义；布局为 ostd trap 汇编与内核策略的 ABI

pub fn console_write(s: &str);
pub fn console_write_bytes(bytes: &[u8]);
pub fn exit(code: i32) -> !;
pub fn halt() -> !;
pub fn fence();
pub fn flush_tlb();
pub fn busy_wait_ms(ms: u64);
pub fn current_time_us() -> u64;
pub fn current_time_ms() -> u64;
pub fn ram_range() -> (PhysAddr, PhysAddr);
pub fn kernel_identity_range() -> (PhysAddr, PhysAddr);
pub fn mmio_identity_range() -> (PhysAddr, PhysAddr);
pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)];
pub fn pci_ecam() -> Option<(PhysAddr, usize)>;
pub fn pci_mmio_window() -> Option<(PhysAddr, usize)>;
pub fn enable_timer_interrupt();
pub fn acknowledge_timer_interrupt();
pub fn set_next_timer_after_us(delta_us: u64);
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

平台差异（`ostd::hal` 当前值）：

| 项 | riscv64 | loongarch64 | host 回退 |
| --- | --- | --- | --- |
| `USER_MODE_SUPPORTED` | `true` | `true` | `false` |
| `CLONE_TLS_ARG` / `CLONE_CHILD_TID_ARG` | `3` / `4` | `4` / `3` | `4` / `3` |
| `ELF_MACHINE` | `243` | `258` | `0` |
| `ARCH_NAME` | `"riscv64"` | `"loongarch64"` | `"host"` |
| `USER_VA_LIMIT` | `1 << 39` | `1 << 47` | `1 << 39` |
| `USER_STACK_TOP` | `0x0000_0000_7fff_f000` | 同左 | `0` |
| `USER_STACK_PAGES` | `256` | `256` | `0` |
| `USER_STACK_INITIAL_OFFSET` | `16` | `16` | `0` |
| `RT_SIGFRAME_SIZE` / `UC_OFFSET` | `1088` / `128` | `576` / `128` | 见 `trap_stub` |
| `SIGRETURN_TRAMPOLINE_VA` | `0x0000_003f_ffff_f000` | 同左 | 见 `trap_stub` |
| `virtio_mmio_slots()` | 8 个槽（`0x1000_1000` 起，每槽 `0x1000`） | 空 | 空 |
| `pci_ecam()` / `pci_mmio_window()` | `None` / `None` | `Some((0x2000_0000, 0x0800_0000))` / `Some((0x4000_0000, 0x4000_0000))` | `None` / `None` |
| `ram_range()` | `(0x8400_0000, 0x8400_0000 + FRAME_POOL_BYTES)` | `(0x0400_0000, 0x0400_0000 + FRAME_POOL_BYTES)` | `(0, 0)` |

`TrapFrame` 安全方法（内核 trap 策略使用）：`is_syscall() -> bool`、`is_write_page_fault() -> bool`、`is_timer_interrupt() -> bool`、`syscall_number() -> usize`、`syscall_args() -> [usize; 6]`、`syscall_arg(usize) -> Option<usize>`、`set_syscall_arg(usize, usize) -> bool`、`set_syscall_return(isize)`、`reg(usize) -> Option<usize>`、`set_reg(usize, usize) -> bool`、`sp() -> UserAddr`、`set_sp(UserAddr)`、`ra() -> UserAddr`、`set_ra(UserAddr)`、`set_sepc(UserAddr)`、`advance_sepc(usize)`、`rewind_sepc(usize)`、`set_tls(usize)`、`fork_child(Option<UserAddr>) -> TrapFrame`、`reset_user(UserAddr, UserAddr)`、`cause() -> usize`、`sepc() -> UserAddr`、`stval() -> UserAddr`。`enter_user_root`/`switch_root` 只在 `ostd::hal` 内 `pub(crate)`，内核经 `ostd::task::{enter_user, enter_user_root_phys}` 与 `AddressSpace::activate` 调用。

## 不变量与使用约束

- `hal` 的所有转发函数为安全函数；底层 `unsafe` 仅在 `ostd::hal` 内。
- `TrapFrame::fork_child` 把子进程 `a0` 清零并可覆盖 `sp`；`reset_user` 清空通用寄存器并设置 `sepc=entry`、`sp=stack_pointer`。
- 信号帧编解码当前已由 HAL 提供（riscv64/loongarch64），但 `kernel/src` 尚未接入信号投递；`hal::api` 为空。
- `exit`/`halt` 不返回；`fence`/`flush_tlb` 对应平台内存屏障/TLB 刷新；`current_time_us`/`current_time_ms` 为单调时间。
