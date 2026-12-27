//! Hardware abstraction layer for supported platforms.
//!
//! All platform-specific code (boot entry, console, shutdown, memory map
//! constants, memory barriers) lives here inside `ostd`, keeping `unsafe`
//! confined to the privileged core.

pub const PAGE_SIZE: usize = ax_memory_addr::PAGE_SIZE_4K;

mod signal;
pub use signal::{SignalAltStack, SignalFrameState, SignalInfo};

/// Physical frame pool size in MiB, configurable via `SPARKLE_FRAME_POOL_MB`.
pub const FRAME_POOL_MB: usize = match option_env!("SPARKLE_FRAME_POOL_MB") {
    Some(value) => crate::config::parse_usize(value.as_bytes(), 128),
    None => 128,
};
/// Physical frame pool size in bytes.
pub const FRAME_POOL_BYTES: usize = FRAME_POOL_MB * 1024 * 1024;

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod host;
#[cfg(target_arch = "loongarch64")]
pub(crate) mod loongarch64;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod paging_stub;
#[cfg(target_arch = "riscv64")]
pub(crate) mod riscv64;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod trap_stub;

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
use host as platform;
#[cfg(target_arch = "loongarch64")]
use loongarch64 as platform;
#[cfg(target_arch = "riscv64")]
use riscv64 as platform;

pub(crate) use platform::paging;
pub use platform::{
    ARCH_NAME, CLONE_CHILD_TID_ARG, CLONE_TLS_ARG, ELF_MACHINE, RT_SIGFRAME_SIZE,
    RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA, TrapFrame,
    USER_MODE_SUPPORTED, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
    USER_VA_LIMIT, acknowledge_timer_interrupt, busy_wait_ms, console_write, console_write_bytes,
    current_time_ms, current_time_us, decode_rt_sigframe, enable_timer_interrupt,
    encode_rt_sigframe, exit, fence, flush_tlb, halt, kernel_identity_range, mmio_identity_range,
    pci_ecam, pci_mmio_window, ram_range, set_next_timer_after_us, virtio_mmio_slots,
};
pub(crate) use platform::{enter_user_root, switch_root};
