use crate::hal::virtio_mmio_slots;
use crate::mmio::MmioRegion;
use virtio::Transport;

const MAGIC: u32 = 0x7472_6976;
const DEVICE_ID_BLOCK: u32 = 2;

pub(crate) struct MmioTransport {
    region: MmioRegion,
    modern: bool,
}

impl MmioTransport {
    pub(crate) fn probe() -> Option<Self> {
        for &(base, len) in virtio_mmio_slots() {
            let region = MmioRegion::new(base, len);
            if region.read32(0x000) != MAGIC {
                continue;
            }
            let version = region.read32(0x004);
            if !matches!(version, 1 | 2) {
                continue;
            }
            if region.read32(0x008) != DEVICE_ID_BLOCK {
                continue;
            }
            let modern = version == 2;
            if !modern {
                region.write32(0x028, 4096);
            }
            return Some(Self { region, modern });
        }
        None
    }
}

impl Transport for MmioTransport {
    type Buffer = crate::dma::DmaBuffer;

    fn alloc_buffer(&self, size: usize, align: usize) -> Option<Self::Buffer> {
        crate::dma::DmaBuffer::alloc(size, align)
    }

    fn is_modern(&self) -> bool {
        self.modern
    }

    fn reset(&mut self) {
        self.region.write8(0x070, 0);
    }

    fn status(&self) -> u8 {
        self.region.read8(0x070)
    }

    fn set_status(&mut self, status: u8) {
        self.region.write8(0x070, status);
    }

    fn device_features(&self) -> u64 {
        if self.modern {
            self.region.write32(0x010, 0);
            let lo = self.region.read32(0x014) as u64;
            self.region.write32(0x010, 1);
            let hi = self.region.read32(0x014) as u64;
            lo | (hi << 32)
        } else {
            self.region.read32(0x010) as u64
        }
    }

    fn set_driver_features(&mut self, features: u64) {
        if self.modern {
            self.region.write32(0x020, 0);
            self.region.write32(0x024, features as u32);
            self.region.write32(0x020, 1);
            self.region.write32(0x024, (features >> 32) as u32);
        } else {
            self.region.write32(0x020, features as u32);
        }
    }

    fn queue_max_size(&mut self, queue: u16) -> u16 {
        self.region.write32(0x030, queue as u32);
        self.region.read32(0x034).min(u16::MAX as u32) as u16
    }

    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: u64,
        avail_phys: u64,
        used_phys: u64,
    ) {
        self.region.write32(0x030, queue as u32);
        self.region.write32(0x038, size as u32);
        if self.modern {
            self.region.write32(0x080, desc_phys as u32);
            self.region.write32(0x084, (desc_phys >> 32) as u32);
            self.region.write32(0x090, avail_phys as u32);
            self.region.write32(0x094, (avail_phys >> 32) as u32);
            self.region.write32(0x0a0, used_phys as u32);
            self.region.write32(0x0a4, (used_phys >> 32) as u32);
            self.region.write32(0x044, 1);
        } else {
            self.region.write32(0x03c, 4096);
            self.region.write32(0x040, (desc_phys >> 12) as u32);
        }
    }

    fn notify(&mut self, queue: u16) {
        self.region.write32(0x050, queue as u32);
    }

    fn read_device_config_u32(&self, offset: usize) -> u32 {
        self.region.read32(0x100 + offset)
    }
}
