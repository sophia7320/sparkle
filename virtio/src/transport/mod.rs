use ostd::mm::PhysAddr;

pub(crate) mod mmio;
pub(crate) mod pci;

/// Register-level interface to a virtio device (one queue, polling mode).
pub(crate) trait Transport {
    /// Whether the transport uses the modern (v1.0+) interface.
    fn is_modern(&self) -> bool;

    fn reset(&mut self);
    fn status(&self) -> u8;
    fn set_status(&mut self, status: u8);

    fn device_features(&self) -> u64;
    fn set_driver_features(&mut self, features: u64);

    /// Selects `queue` and returns its maximum size.
    fn queue_max_size(&mut self, queue: u16) -> u16;

    /// Programs `queue` with the physical addresses of desc/avail/used.
    /// Queue layout is desc @0, avail @256, used @4096 in an 8 KiB
    /// page-aligned region. For legacy MMIO with QueueAlign=4096,
    /// `desc_phys` is the region base and the other addresses are ignored.
    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: PhysAddr,
        avail_phys: PhysAddr,
        used_phys: PhysAddr,
    );

    fn notify(&mut self, queue: u16);

    /// Reads a 32-bit device config field (capacity is read as two u32s).
    fn read_device_config_u32(&self, offset: usize) -> u32;
}

pub(crate) enum DeviceTransport {
    Mmio(mmio::MmioTransport),
    Pci(pci::PciTransport),
}

impl Transport for DeviceTransport {
    fn is_modern(&self) -> bool {
        match self {
            Self::Mmio(t) => t.is_modern(),
            Self::Pci(t) => t.is_modern(),
        }
    }

    fn reset(&mut self) {
        match self {
            Self::Mmio(t) => t.reset(),
            Self::Pci(t) => t.reset(),
        }
    }

    fn status(&self) -> u8 {
        match self {
            Self::Mmio(t) => t.status(),
            Self::Pci(t) => t.status(),
        }
    }

    fn set_status(&mut self, status: u8) {
        match self {
            Self::Mmio(t) => t.set_status(status),
            Self::Pci(t) => t.set_status(status),
        }
    }

    fn device_features(&self) -> u64 {
        match self {
            Self::Mmio(t) => t.device_features(),
            Self::Pci(t) => t.device_features(),
        }
    }

    fn set_driver_features(&mut self, features: u64) {
        match self {
            Self::Mmio(t) => t.set_driver_features(features),
            Self::Pci(t) => t.set_driver_features(features),
        }
    }

    fn queue_max_size(&mut self, queue: u16) -> u16 {
        match self {
            Self::Mmio(t) => t.queue_max_size(queue),
            Self::Pci(t) => t.queue_max_size(queue),
        }
    }

    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: PhysAddr,
        avail_phys: PhysAddr,
        used_phys: PhysAddr,
    ) {
        match self {
            Self::Mmio(t) => t.setup_queue(queue, size, desc_phys, avail_phys, used_phys),
            Self::Pci(t) => t.setup_queue(queue, size, desc_phys, avail_phys, used_phys),
        }
    }

    fn notify(&mut self, queue: u16) {
        match self {
            Self::Mmio(t) => t.notify(queue),
            Self::Pci(t) => t.notify(queue),
        }
    }

    fn read_device_config_u32(&self, offset: usize) -> u32 {
        match self {
            Self::Mmio(t) => t.read_device_config_u32(offset),
            Self::Pci(t) => t.read_device_config_u32(offset),
        }
    }
}

/// Probes MMIO slots first, then PCI.
pub(crate) fn probe_transport() -> Option<DeviceTransport> {
    if let Some(t) = mmio::MmioTransport::probe() {
        return Some(DeviceTransport::Mmio(t));
    }
    if let Some(t) = pci::PciTransport::probe() {
        return Some(DeviceTransport::Pci(t));
    }
    None
}
