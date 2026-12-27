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
pub const FRAME_POOL_MB: usize;      // 编译期 SPARKLE_FRAME_POOL_MB；Makefile 默认 256，未设置时回退 128
pub const FRAME_POOL_BYTES: usize;   // FRAME_POOL_MB * 1024 * 1024
pub struct SignalInfo { pub signo: i32, pub errno: i32, pub code: i32, pub pid: u32 }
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
| `SIGRETURN_TRAMPOLINE_BYTES` | `&[0x93,0x08,0xb0,0x08,0x73,0x00,0x00,0x00]` | `&[0x0b,0x2c,0x82,0x03,0x00,0x00,0x2b,0x00]` | 见 `trap_stub` |
| `virtio_mmio_slots()` | 8 个槽（`0x1000_1000` 起，每槽 `0x1000`） | 空 | 空 |
| `pci_ecam()` / `pci_mmio_window()` | `None` / `None` | `Some((0x2000_0000, 0x0800_0000))` / `Some((0x4000_0000, 0x4000_0000))` | `None` / `None` |
| `ram_range()` | `(0x8400_0000, 0x8400_0000 + FRAME_POOL_BYTES)` | `(0x0400_0000, min(0x0400_0000 + FRAME_POOL_BYTES, 0x1000_0000))` | `(0, 0)` |

`TrapFrame` 安全方法（内核 trap 策略与信号投递使用）：`is_syscall() -> bool`、`is_write_page_fault() -> bool`、`is_timer_interrupt() -> bool`、`syscall_number() -> usize`、`syscall_args() -> [usize; 6]`、`syscall_arg(usize) -> Option<usize>`、`set_syscall_arg(usize, usize) -> bool`、`set_syscall_return(isize)`、`reg(usize) -> Option<usize>`、`set_reg(usize, usize) -> bool`、`sp() -> UserAddr`、`set_sp(UserAddr)`、`ra() -> UserAddr`、`set_ra(UserAddr)`、`set_sepc(UserAddr)`、`set_user_interrupts_enabled(bool)`、`advance_sepc(usize)`、`rewind_sepc(usize)`、`set_tls(usize)`、`fork_child(Option<UserAddr>) -> TrapFrame`、`reset_user(UserAddr, UserAddr)`、`cause() -> usize`、`sepc() -> UserAddr`、`stval() -> UserAddr`。`enter_user_root`/`switch_root` 只在 `ostd::hal` 内 `pub(crate)`，内核经 `ostd::task::{enter_user, enter_user_root_phys}` 与 `AddressSpace::activate` 调用。

## 不变量与使用约束

- `hal` 的所有转发函数为安全函数；底层 `unsafe` 仅在 `ostd::hal` 内。
- `TrapFrame::fork_child` 把子进程 `a0` 清零并可覆盖 `sp`；`reset_user` 清空通用寄存器并设置 `sepc=entry`、`sp=stack_pointer`；信号投递通过 `set_syscall_arg`/`set_ra`/`set_sepc`/`set_sp`/`set_user_interrupts_enabled` 构造用户处理函数现场，`sigreturn` 通过 `decode_rt_sigframe` 恢复寄存器、PC、mask 与 altstack。
- 信号帧编解码（`encode_rt_sigframe`/`decode_rt_sigframe`）与 `SignalInfo { signo, errno, code, pid }`/`SignalAltStack`/`SignalFrameState` 已被 `task/process.rs` 的信号投递、`rt_sigreturn` 与 `rt_sigtimedwait` 使用；`SignalInfo.pid` 写入 `siginfo_t` 偏移 16 作为 `si_pid`（发送方进程 `tgid`）。`kernel/src/task/elf.rs` 把 `SIGRETURN_TRAMPOLINE_BYTES` 映射到 `SIGRETURN_TRAMPOLINE_VA` 页（R+X）。`enable_timer_interrupt`/`acknowledge_timer_interrupt`/`set_next_timer_after_us` 已由 `task/process.rs` 的定时器调度使用（`start_init` 启用 `enable_timer_interrupt`，`rearm_timer` 编程下一次中断，`handle_timer_interrupt` 确认中断）。`hal::api` 为空。
- `exit`/`halt` 不返回；`fence`/`flush_tlb` 对应平台内存屏障/TLB 刷新；`current_time_us`/`current_time_ms` 为单调时间，供 `ITIMER_REAL`、睡眠与 futex/poll 截止转换使用。
- `RT_SIGFRAME_SIZE` 为 0 的 host/stub 配置下，信号投递函数返回无帧支持状态，`trap.rs` 的用户故障路径退化为日志 + `exit(1)`；`task/api.rs` 的 `rt_sigreturn` 返回 `EINVAL`。
