//! Platform virtio drivers implemented over `ostd` DMA/MMIO primitives.

mod mmio;
mod pci;

pub use virtio::{
    BlockError, MAX_PACKET_SIZE, NetError, PacketIo, RX_BUFFER_COUNT, SECTOR_SIZE, TX_BUFFER_COUNT,
};

/// DMA buffer adapter implementing [`virtio::DmaBuffer`] over `ostd::dma::DmaBuffer`.
pub struct DmaBuffer(ostd::dma::DmaBuffer);

impl DmaBuffer {
    fn alloc(size: usize, align: usize) -> Option<Self> {
        ostd::dma::DmaBuffer::alloc(size, align).map(Self)
    }
}

/// Concrete block device type using the platform Virtio transport.
pub type VirtioBlk = virtio::VirtioBlk<DeviceTransport>;

/// Concrete network device type using the platform Virtio transport.
pub type VirtioNet = virtio::VirtioNet<DeviceTransport>;

impl virtio::DmaBuffer for DmaBuffer {
    fn phys_addr(&self) -> u64 {
        self.0.phys_addr().as_usize() as u64
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn read_u8(&self, offset: usize) -> u8 {
        self.0.read_u8(offset)
    }

    fn read_u16(&self, offset: usize) -> u16 {
        self.0.read_u16(offset)
    }

    fn read_u32(&self, offset: usize) -> u32 {
        self.0.read_u32(offset)
    }

    fn read_u64(&self, offset: usize) -> u64 {
        self.0.read_u64(offset)
    }

    fn write_u8(&mut self, offset: usize, value: u8) {
        self.0.write_u8(offset, value);
    }

    fn write_u16(&mut self, offset: usize, value: u16) {
        self.0.write_u16(offset, value);
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        self.0.write_u32(offset, value);
    }

    fn write_u64(&mut self, offset: usize, value: u64) {
        self.0.write_u64(offset, value);
    }

    fn copy_to_slice(&self, offset: usize, dst: &mut [u8]) {
        self.0.copy_to_slice(offset, dst);
    }

    fn copy_from_slice(&mut self, offset: usize, src: &[u8]) {
        self.0.copy_from_slice(offset, src);
    }

    fn fence(&self) {
        crate::hal::fence();
    }
}

enum DeviceTransportInner {
    Mmio(mmio::MmioTransport),
    Pci(pci::PciTransport),
}

/// Transport selected for the probed virtio-blk device.
pub struct DeviceTransport(DeviceTransportInner);

impl virtio::Transport for DeviceTransport {
    type Buffer = DmaBuffer;

    fn alloc_buffer(&self, size: usize, align: usize) -> Option<Self::Buffer> {
        DmaBuffer::alloc(size, align)
    }

    fn is_modern(&self) -> bool {
        match &self.0 {
            DeviceTransportInner::Mmio(t) => t.is_modern(),
            DeviceTransportInner::Pci(t) => t.is_modern(),
        }
    }

    fn reset(&mut self) {
        match &mut self.0 {
            DeviceTransportInner::Mmio(t) => t.reset(),
            DeviceTransportInner::Pci(t) => t.reset(),
        }
    }

    fn status(&self) -> u8 {
        match &self.0 {
            DeviceTransportInner::Mmio(t) => t.status(),
            DeviceTransportInner::Pci(t) => t.status(),
        }
    }

    fn set_status(&mut self, status: u8) {
        match &mut self.0 {
            DeviceTransportInner::Mmio(t) => t.set_status(status),
            DeviceTransportInner::Pci(t) => t.set_status(status),
        }
    }

    fn device_features(&self) -> u64 {
        match &self.0 {
            DeviceTransportInner::Mmio(t) => t.device_features(),
            DeviceTransportInner::Pci(t) => t.device_features(),
        }
    }

    fn set_driver_features(&mut self, features: u64) {
        match &mut self.0 {
            DeviceTransportInner::Mmio(t) => t.set_driver_features(features),
            DeviceTransportInner::Pci(t) => t.set_driver_features(features),
        }
    }

    fn queue_max_size(&mut self, queue: u16) -> u16 {
        match &mut self.0 {
            DeviceTransportInner::Mmio(t) => t.queue_max_size(queue),
            DeviceTransportInner::Pci(t) => t.queue_max_size(queue),
        }
    }

    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: u64,
        avail_phys: u64,
        used_phys: u64,
    ) {
        match &mut self.0 {
            DeviceTransportInner::Mmio(t) => {
                t.setup_queue(queue, size, desc_phys, avail_phys, used_phys)
            }
            DeviceTransportInner::Pci(t) => {
                t.setup_queue(queue, size, desc_phys, avail_phys, used_phys)
            }
        }
    }

    fn notify(&mut self, queue: u16) {
        match &mut self.0 {
            DeviceTransportInner::Mmio(t) => t.notify(queue),
            DeviceTransportInner::Pci(t) => t.notify(queue),
        }
    }

    fn read_device_config_u32(&self, offset: usize) -> u32 {
        match &self.0 {
            DeviceTransportInner::Mmio(t) => t.read_device_config_u32(offset),
            DeviceTransportInner::Pci(t) => t.read_device_config_u32(offset),
        }
    }
}

/// Probes the first matching virtio device: MMIO first, then PCI.
fn probe_transport(mmio_device_id: u32, pci_device_ids: &[u16]) -> Option<DeviceTransport> {
    mmio::MmioTransport::probe(mmio_device_id)
        .map(|t| DeviceTransport(DeviceTransportInner::Mmio(t)))
        .or_else(|| {
            pci::PciTransport::probe(pci_device_ids)
                .map(|t| DeviceTransport(DeviceTransportInner::Pci(t)))
        })
}

/// Probes the first virtio-blk device: MMIO first, then PCI.
pub fn probe_block() -> Option<VirtioBlk> {
    VirtioBlk::new(probe_transport(2, &[0x1001, 0x1042])?)
}

/// Probes the first virtio-net device: MMIO first, then PCI.
pub fn probe_net() -> Option<VirtioNet> {
    VirtioNet::new(probe_transport(virtio::DEVICE_TYPE_NET, &[0x1000, 0x1041])?)
}
