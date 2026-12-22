//! Platform memory map constants for QEMU virt machines.

#[cfg(target_arch = "riscv64")]
const VIRTIO_MMIO_SLOTS: [(usize, usize); 8] = [
    (0x1000_1000, 0x1000),
    (0x1000_2000, 0x1000),
    (0x1000_3000, 0x1000),
    (0x1000_4000, 0x1000),
    (0x1000_5000, 0x1000),
    (0x1000_6000, 0x1000),
    (0x1000_7000, 0x1000),
    (0x1000_8000, 0x1000),
];

/// Virtio-mmio slots as `(base, length)` pairs.
#[cfg(target_arch = "riscv64")]
pub fn virtio_mmio_slots() -> &'static [(usize, usize)] {
    &VIRTIO_MMIO_SLOTS
}

/// Virtio-mmio slots as `(base, length)` pairs.
#[cfg(target_arch = "loongarch64")]
pub fn virtio_mmio_slots() -> &'static [(usize, usize)] {
    &[]
}

/// PCI ECAM window as `(base, size)`, if available.
#[cfg(target_arch = "riscv64")]
pub fn pci_ecam() -> Option<(usize, usize)> {
    None
}

/// PCI ECAM window as `(base, size)`, if available.
#[cfg(target_arch = "loongarch64")]
pub fn pci_ecam() -> Option<(usize, usize)> {
    Some((0x2000_0000, 0x0800_0000))
}

/// PCI MMIO window as `(base, size)`, if available.
#[cfg(target_arch = "riscv64")]
pub fn pci_mmio_window() -> Option<(usize, usize)> {
    None
}

/// PCI MMIO window as `(base, size)`, if available.
#[cfg(target_arch = "loongarch64")]
pub fn pci_mmio_window() -> Option<(usize, usize)> {
    Some((0x4000_0000, 0x4000_0000))
}
