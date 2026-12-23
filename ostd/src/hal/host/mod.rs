//! Host fallback for IDE analysis and host `cargo check`.
//!
//! This module is never used on supported bare-metal targets.

pub const ELF_MACHINE: u16 = 0;
pub const USER_STACK_TOP: usize = 0;
pub const USER_STACK_PAGES: usize = 0;
pub const USER_STACK_INITIAL_OFFSET: usize = 0;

pub fn console_write(_s: &str) {}

pub fn console_write_bytes(_bytes: &[u8]) {}

pub fn exit(_code: i32) -> ! {
    loop {}
}

pub fn halt() -> ! {
    loop {}
}

pub fn fence() {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

pub fn virtio_mmio_slots() -> &'static [(usize, usize)] {
    &[]
}

pub fn ram_range() -> (usize, usize) {
    (0, 0)
}

pub fn kernel_identity_range() -> (usize, usize) {
    (0, 0)
}

pub fn mmio_identity_range() -> (usize, usize) {
    (0, 0)
}

pub fn pci_ecam() -> Option<(usize, usize)> {
    None
}

pub fn pci_mmio_window() -> Option<(usize, usize)> {
    None
}
