use ostd::hal::virtio_mmio_slots;
use ostd::mm::PhysAddr;
use ostd::mmio::MmioRegion;

use super::Transport;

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
            if version != 1 && version != 2 {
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
        let max = self.region.read32(0x034);
        if max > u16::MAX as u32 {
            u16::MAX
        } else {
            max as u16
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
        self.region.write32(0x030, queue as u32);
        self.region.write32(0x038, size as u32);
        if self.modern {
            let desc = desc_phys.as_usize() as u64;
            self.region.write32(0x080, desc as u32);
            self.region.write32(0x084, (desc >> 32) as u32);
            let avail = avail_phys.as_usize() as u64;
            self.region.write32(0x090, avail as u32);
            self.region.write32(0x094, (avail >> 32) as u32);
            let used = used_phys.as_usize() as u64;
            self.region.write32(0x0a0, used as u32);
            self.region.write32(0x0a4, (used >> 32) as u32);
            self.region.write32(0x044, 1);
        } else {
            self.region.write32(0x03c, 4096);
            self.region.write32(0x040, (desc_phys.as_usize() >> 12) as u32);
        }
    }

    fn notify(&mut self, queue: u16) {
        self.region.write32(0x050, queue as u32);
    }

    fn read_device_config_u32(&self, offset: usize) -> u32 {
        self.region.read32(0x100 + offset)
    }
}
