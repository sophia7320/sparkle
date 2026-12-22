//! Hardware abstraction layer for supported platforms.
//!
//! All platform-specific code (boot entry, console, shutdown, memory map
//! constants, memory barriers) lives here inside `ostd`, keeping `unsafe`
//! confined to the privileged core.

#[cfg(target_arch = "riscv64")]
mod riscv64;
#[cfg(target_arch = "riscv64")]
pub use riscv64::{
    console_write, exit, fence, halt, pci_ecam, pci_mmio_window, ram_range, virtio_mmio_slots,
};

#[cfg(target_arch = "loongarch64")]
mod loongarch64;
#[cfg(target_arch = "loongarch64")]
pub use loongarch64::{
    console_write, exit, fence, halt, pci_ecam, pci_mmio_window, ram_range, virtio_mmio_slots,
};

#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
mod host;
#[cfg(not(any(target_arch = "riscv64", target_arch = "loongarch64")))]
pub use host::{
    console_write, exit, fence, halt, pci_ecam, pci_mmio_window, ram_range, virtio_mmio_slots,
};
