//! Platform virtio-blk driver implemented over `ostd` DMA/MMIO primitives.

use crate::dma::DmaBuffer;

mod mmio;
mod pci;

pub use virtio::{BlockError, SECTOR_SIZE};

/// Concrete block device type using the platform Virtio transport.
pub type VirtioBlk = virtio::VirtioBlk<DeviceTransport>;

impl virtio::DmaBuffer for DmaBuffer {
    fn phys_addr(&self) -> u64 {
        DmaBuffer::phys_addr(self).as_usize() as u64
    }

    fn len(&self) -> usize {
        DmaBuffer::len(self)
    }

    fn read_u8(&self, offset: usize) -> u8 {
        DmaBuffer::read_u8(self, offset)
    }

    fn read_u16(&self, offset: usize) -> u16 {
        DmaBuffer::read_u16(self, offset)
    }

    fn read_u32(&self, offset: usize) -> u32 {
        DmaBuffer::read_u32(self, offset)
    }

    fn read_u64(&self, offset: usize) -> u64 {
        DmaBuffer::read_u64(self, offset)
    }

    fn write_u8(&mut self, offset: usize, value: u8) {
        DmaBuffer::write_u8(self, offset, value);
    }

    fn write_u16(&mut self, offset: usize, value: u16) {
        DmaBuffer::write_u16(self, offset, value);
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        DmaBuffer::write_u32(self, offset, value);
    }

    fn write_u64(&mut self, offset: usize, value: u64) {
        DmaBuffer::write_u64(self, offset, value);
    }

    fn copy_to_slice(&self, offset: usize, dst: &mut [u8]) {
        DmaBuffer::copy_to_slice(self, offset, dst);
    }

    fn copy_from_slice(&mut self, offset: usize, src: &[u8]) {
        DmaBuffer::copy_from_slice(self, offset, src);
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

/// Probes the first virtio-blk device: MMIO first, then PCI.
pub fn probe_block() -> Option<VirtioBlk> {
    let transport = mmio::MmioTransport::probe()
        .map(|t| DeviceTransport(DeviceTransportInner::Mmio(t)))
        .or_else(|| {
            pci::PciTransport::probe()
                .map(|t| DeviceTransport(DeviceTransportInner::Pci(t)))
        })?;
    VirtioBlk::new(transport)
}
