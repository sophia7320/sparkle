use crate::hal::{pci_ecam, pci_mmio_window};
use crate::mm::MemoryAddr;
use crate::mmio::MmioRegion;
use virtio::Transport;

const COMMON_CFG: u8 = 1;
const NOTIFY_CFG: u8 = 2;
const DEVICE_CFG: u8 = 4;

const QUEUE_DESC: usize = 0x20;
const QUEUE_DRIVER: usize = 0x28;
const QUEUE_DEVICE: usize = 0x30;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct PciCommand: u16 {
        const MEMORY_SPACE = 0x2;
        const BUS_MASTER = 0x4;
    }
}

pub(crate) struct PciTransport {
    common: MmioRegion,
    notify: MmioRegion,
    device: MmioRegion,
    notify_multiplier: u32,
}

impl PciTransport {
    fn find_device(ecam: &MmioRegion) -> Option<usize> {
        (0..32usize)
            .flat_map(|dev| (0..8usize).map(move |func| (dev << 15) | (func << 12)))
            .find(|&offset| {
                let id = ecam.read32(offset);
                if id == 0xffff_ffff {
                    return false;
                }
                let vendor = (id & 0xffff) as u16;
                let device = (id >> 16) as u16;
                vendor == 0x1af4 && matches!(device, 0x1001 | 0x1042)
            })
    }

    pub(crate) fn probe() -> Option<Self> {
        let (ecam_base, ecam_size) = pci_ecam()?;
        let (win_base, win_size) = pci_mmio_window()?;
        let ecam = MmioRegion::new(ecam_base, ecam_size);

        let dev_off = Self::find_device(&ecam)?;

        let mut command = PciCommand::from_bits_retain(ecam.read16(dev_off + 0x04));
        let bar_lo = ecam.read32(dev_off + 0x20);
        let bar_hi = ecam.read32(dev_off + 0x24);

        // Size the 64-bit BAR4.
        command.remove(PciCommand::MEMORY_SPACE);
        ecam.write16(dev_off + 0x04, command.bits());
        ecam.write32(dev_off + 0x20, 0xffff_ffff);
        ecam.write32(dev_off + 0x24, 0xffff_ffff);
        let mask_lo = ecam.read32(dev_off + 0x20);
        let mask_hi = ecam.read32(dev_off + 0x24);
        ecam.write32(dev_off + 0x20, bar_lo);
        ecam.write32(dev_off + 0x24, bar_hi);

        let mask = ((mask_hi as u64) << 32) | ((mask_lo as u64) & !0xf);
        let size_u64 = (!mask).wrapping_add(1);
        if size_u64 < 0x4000 {
            return None;
        }
        let size = size_u64 as usize;
        if win_base.checked_add(size)? > win_base.checked_add(win_size)? {
            return None;
        }

        ecam.write32(dev_off + 0x20, win_base.as_usize() as u32);
        ecam.write32(dev_off + 0x24, (win_base.as_usize() as u64 >> 32) as u32);
        command.insert(PciCommand::MEMORY_SPACE | PciCommand::BUS_MASTER);
        ecam.write16(dev_off + 0x04, command.bits());

        // Parse capabilities.
        let mut common: Option<MmioRegion> = None;
        let mut notify: Option<MmioRegion> = None;
        let mut device: Option<MmioRegion> = None;
        let mut notify_multiplier: u32 = 0;

        let mut ptr = ecam.read8(dev_off + 0x34) as usize;
        for _ in 0..48 {
            if ptr == 0 {
                break;
            }
            let hdr = ecam.read32(dev_off + ptr);
            let cap_id = (hdr & 0xff) as u8;
            let next = ((hdr >> 8) & 0xff) as usize;
            let cfg_type = ((hdr >> 24) & 0xff) as u8;
            if cap_id == 0x09 {
                let bar = ecam.read8(dev_off + ptr + 4) as u32;
                let offset = ecam.read32(dev_off + ptr + 8) as usize;
                let length = ecam.read32(dev_off + ptr + 12) as usize;
                if bar == 4 {
                    match cfg_type {
                        COMMON_CFG => {
                            common = Some(MmioRegion::new(win_base.add(offset), length))
                        }
                        NOTIFY_CFG => {
                            notify_multiplier = ecam.read32(dev_off + ptr + 16);
                            notify = Some(MmioRegion::new(win_base.add(offset), length));
                        }
                        DEVICE_CFG => {
                            device = Some(MmioRegion::new(win_base.add(offset), length))
                        }
                        _ => {}
                    }
                }
            }
            ptr = next;
        }

        Some(Self {
            common: common?,
            notify: notify?,
            device: device?,
            notify_multiplier,
        })
    }
}

impl Transport for PciTransport {
    type Buffer = crate::dma::DmaBuffer;

    fn alloc_buffer(&self, size: usize, align: usize) -> Option<Self::Buffer> {
        crate::dma::DmaBuffer::alloc(size, align)
    }

    fn is_modern(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.common.write8(0x14, 0);
    }

    fn status(&self) -> u8 {
        self.common.read8(0x14)
    }

    fn set_status(&mut self, status: u8) {
        self.common.write8(0x14, status);
    }

    fn device_features(&self) -> u64 {
        self.common.write32(0x00, 0);
        let lo = self.common.read32(0x04);
        self.common.write32(0x00, 1);
        let hi = self.common.read32(0x04);
        (lo as u64) | ((hi as u64) << 32)
    }

    fn set_driver_features(&mut self, features: u64) {
        self.common.write32(0x08, 0);
        self.common.write32(0x0c, features as u32);
        self.common.write32(0x08, 1);
        self.common.write32(0x0c, (features >> 32) as u32);
    }

    fn queue_max_size(&mut self, queue: u16) -> u16 {
        self.common.write16(0x16, queue);
        self.common.read16(0x18)
    }

    fn setup_queue(
        &mut self,
        queue: u16,
        size: u16,
        desc_phys: u64,
        avail_phys: u64,
        used_phys: u64,
    ) {
        self.common.write16(0x16, queue);
        self.common.write16(0x18, size);
        self.common.write64(QUEUE_DESC, desc_phys);
        self.common.write64(QUEUE_DRIVER, avail_phys);
        self.common.write64(QUEUE_DEVICE, used_phys);
        self.common.write16(0x1c, 1);
    }

    fn notify(&mut self, queue: u16) {
        self.common.write16(0x16, queue);
        let offset = self.common.read16(0x1e);
        let addr = (offset as usize) * (self.notify_multiplier as usize);
        self.notify.write16(addr, queue);
    }

    fn read_device_config_u32(&self, offset: usize) -> u32 {
        self.device.read32(offset)
    }
}
