//! Host fallback for IDE analysis and host `cargo check`.
//!
//! This module is never used on supported bare-metal targets.

use crate::mm::{PhysAddr, UserAddr};

pub(crate) use super::paging_stub as paging;
pub use super::trap_stub::{
    RT_SIGFRAME_SIZE, RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA,
    TrapFrame, decode_rt_sigframe, encode_rt_sigframe,
};

pub const USER_MODE_SUPPORTED: bool = false;
pub const CLONE_TLS_ARG: usize = 4;
pub const CLONE_CHILD_TID_ARG: usize = 3;
pub const ELF_MACHINE: u16 = 0;
pub const ARCH_NAME: &str = "host";
pub const USER_VA_LIMIT: usize = 1 << 39;
pub const USER_STACK_TOP: UserAddr = UserAddr::from_usize(0);
pub const USER_STACK_PAGES: usize = 0;
pub const USER_STACK_INITIAL_OFFSET: usize = 0;

pub fn console_write(_s: &str) {}

pub fn console_write_bytes(_bytes: &[u8]) {}

pub fn exit(_code: i32) -> ! {
    halt()
}

pub fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

pub fn fence() {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)] {
    &[]
}

pub fn ram_range() -> (PhysAddr, PhysAddr) {
    (PhysAddr::from_usize(0), PhysAddr::from_usize(0))
}

pub fn kernel_identity_range() -> (PhysAddr, PhysAddr) {
    (PhysAddr::from_usize(0), PhysAddr::from_usize(0))
}

pub fn mmio_identity_range() -> (PhysAddr, PhysAddr) {
    (PhysAddr::from_usize(0), PhysAddr::from_usize(0))
}

pub fn pci_ecam() -> Option<(PhysAddr, usize)> {
    None
}

pub fn pci_mmio_window() -> Option<(PhysAddr, usize)> {
    None
}

pub fn enable_timer_interrupt() {}

pub fn acknowledge_timer_interrupt() {}

pub fn set_next_timer_after_us(_delta_us: u64) {}

pub fn busy_wait_ms(ms: u64) {
    for _ in 0..ms {
        core::hint::spin_loop();
    }
}

pub fn current_time_ms() -> u64 {
    0
}

pub fn current_time_us() -> u64 {
    0
}

pub fn flush_tlb() {}

pub(crate) fn enter_user_root(
    _root_phys_addr: PhysAddr,
    _entry: UserAddr,
    _stack_top: UserAddr,
) -> ! {
    halt()
}

pub(crate) fn switch_root(_root_phys_addr: PhysAddr) {}
