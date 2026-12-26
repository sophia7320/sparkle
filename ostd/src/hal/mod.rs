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

#[cfg(target_arch = "riscv64")]
pub(crate) mod riscv64;
#[cfg(target_arch = "riscv64")]
pub(crate) use riscv64::paging;
#[cfg(target_arch = "riscv64")]
pub use riscv64::{
    ARCH_NAME, CLONE_CHILD_TID_ARG, CLONE_TLS_ARG, ELF_MACHINE, RT_SIGFRAME_SIZE,
    RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA, TrapFrame,
    USER_MODE_SUPPORTED, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
    USER_VA_LIMIT, acknowledge_timer_interrupt, busy_wait_ms, console_write, console_write_bytes,
    current_time_ms, current_time_us, decode_rt_sigframe, enable_timer_interrupt,
    encode_rt_sigframe, exit, fence, flush_tlb, halt, kernel_identity_range, mmio_identity_range,
    pci_ecam, pci_mmio_window, ram_range, set_next_timer_after_us, virtio_mmio_slots,
};
#[cfg(target_arch = "riscv64")]
pub(crate) use riscv64::{enter_user_root, switch_root};

#[cfg(target_arch = "loongarch64")]
pub(crate) mod loongarch64;
#[cfg(target_arch = "loongarch64")]
pub(crate) use loongarch64::paging;
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::{
    ARCH_NAME, CLONE_CHILD_TID_ARG, CLONE_TLS_ARG, ELF_MACHINE, RT_SIGFRAME_SIZE,
    RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA, TrapFrame,
    USER_MODE_SUPPORTED, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
    USER_VA_LIMIT, acknowledge_timer_interrupt, busy_wait_ms, console_write, console_write_bytes,
    current_time_ms, current_time_us, decode_rt_sigframe, enable_timer_interrupt,
    encode_rt_sigframe, exit, fence, flush_tlb, halt, kernel_identity_range, mmio_identity_range,
    pci_ecam, pci_mmio_window, ram_range, set_next_timer_after_us, virtio_mmio_slots,
};
#[cfg(target_arch = "loongarch64")]
pub(crate) use loongarch64::{enter_user_root, switch_root};

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod paging_stub;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) use paging_stub as paging;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod trap_stub;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
use crate::mm::{PhysAddr, UserAddr};
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub use trap_stub::{
    RT_SIGFRAME_SIZE, RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA,
    TrapFrame, decode_rt_sigframe, encode_rt_sigframe,
};
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) fn enter_user_root(
    _root_phys_addr: PhysAddr,
    _entry: UserAddr,
    _stack_top: UserAddr,
) -> ! {
    halt()
}
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) fn switch_root(_root_phys_addr: PhysAddr) {}
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub fn busy_wait_ms(ms: u64) {
    for _ in 0..ms {
        core::hint::spin_loop();
    }
}
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub fn current_time_ms() -> u64 {
    0
}
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub fn current_time_us() -> u64 {
    0
}
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub fn flush_tlb() {}

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod host;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub use host::{
    ARCH_NAME, CLONE_CHILD_TID_ARG, CLONE_TLS_ARG, ELF_MACHINE, USER_MODE_SUPPORTED,
    USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP, USER_VA_LIMIT,
    acknowledge_timer_interrupt, console_write, console_write_bytes, enable_timer_interrupt, exit,
    fence, halt, kernel_identity_range, mmio_identity_range, pci_ecam, pci_mmio_window, ram_range,
    set_next_timer_after_us, virtio_mmio_slots,
};
