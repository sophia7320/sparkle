//! Hardware abstraction layer for supported platforms.
//!
//! All platform-specific code (boot entry, console, shutdown, memory map
//! constants, memory barriers) lives here inside `ostd`, keeping `unsafe`
//! confined to the privileged core.

pub const PAGE_SIZE: usize = ax_memory_addr::PAGE_SIZE_4K;

#[cfg(target_arch = "riscv64")]
pub(crate) mod riscv64;
#[cfg(target_arch = "riscv64")]
pub use riscv64::{
    ARCH_NAME, ELF_MACHINE, TrapFrame, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES,
    USER_STACK_TOP, USER_VA_LIMIT,
    busy_wait_ms, console_write, console_write_bytes, current_time_ms, current_time_us, exit,
    fence, flush_tlb, halt, kernel_identity_range, mmio_identity_range, pci_ecam,
    pci_mmio_window, ram_range, virtio_mmio_slots,
};
#[cfg(target_arch = "riscv64")]
pub(crate) use riscv64::paging;
#[cfg(target_arch = "riscv64")]
pub(crate) use riscv64::{enter_user_root, switch_root};

#[cfg(target_arch = "loongarch64")]
pub(crate) mod loongarch64;
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::{
    ARCH_NAME, ELF_MACHINE, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
    USER_VA_LIMIT,
    console_write, console_write_bytes, exit, fence, halt, kernel_identity_range,
    mmio_identity_range, pci_ecam, pci_mmio_window, ram_range, virtio_mmio_slots,
};

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub(crate) mod host;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub use host::{
    ARCH_NAME, ELF_MACHINE, USER_STACK_INITIAL_OFFSET, USER_STACK_PAGES, USER_STACK_TOP,
    USER_VA_LIMIT,
    console_write, console_write_bytes, exit, fence, halt, kernel_identity_range,
    mmio_identity_range, pci_ecam, pci_mmio_window, ram_range, virtio_mmio_slots,
};
