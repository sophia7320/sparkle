use crate::queue::{
    DescFlags, Queue, AVAIL_OFFSET, QUEUE_ALIGN, QUEUE_BUFFER_SIZE, QUEUE_SIZE, USED_OFFSET,
};
use crate::transport::{DmaBuffer, Transport};

pub const SECTOR_SIZE: usize = 512;

pub(crate) const MAX_REQUEST_BYTES: usize = 4096;

pub(crate) const REQUEST_BUFFER_SIZE: usize = 8192;
pub(crate) const REQUEST_ALIGN: usize = 4096;
pub(crate) const HEADER_OFFSET: usize = 0;
pub(crate) const DATA_OFFSET: usize = 512;
pub(crate) const STATUS_OFFSET: usize = 4608;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockError {
    InvalidArgument,
    OutOfRange,
    Io,
    Timeout,
}

/// Validates a sector request against the driver limits and device capacity.
pub(crate) fn validate_request(
    sector: u64,
    len: usize,
    capacity: u64,
) -> Result<(), BlockError> {
    if len == 0 {
        return Ok(());
    }
    if len % SECTOR_SIZE != 0 || len > MAX_REQUEST_BYTES {
        return Err(BlockError::InvalidArgument);
    }
    let count = (len / SECTOR_SIZE) as u64;
    if sector.checked_add(count).is_none_or(|end| end > capacity) {
        return Err(BlockError::OutOfRange);
    }
    Ok(())
}

const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_T_OUT: u32 = 1;

const RESET_TIMEOUT: u32 = 1 << 20;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct DeviceStatus: u8 {
        const ACKNOWLEDGE = 1;
        const DRIVER = 2;
        const DRIVER_OK = 4;
        const FEATURES_OK = 8;
    }
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Features: u64 {
        const VERSION_1 = 1 << 32;
    }
}

pub struct VirtioBlk<T: Transport> {
    transport: T,
    queue: Queue<T::Buffer>,
    request: T::Buffer,
    capacity: u64,
}

impl<T: Transport> VirtioBlk<T> {
    pub fn new(mut transport: T) -> Option<Self> {
        transport.reset();
        if !(0..RESET_TIMEOUT).any(|_| transport.status() == 0) {
            return None;
        }

        let mut status = DeviceStatus::ACKNOWLEDGE | DeviceStatus::DRIVER;
        transport.set_status(status.bits());

        let modern = transport.is_modern();
        let dev_features = Features::from_bits_truncate(transport.device_features());
        if modern {
            if !dev_features.contains(Features::VERSION_1) {
                return None;
            }
            transport.set_driver_features(Features::VERSION_1.bits());
            status |= DeviceStatus::FEATURES_OK;
            transport.set_status(status.bits());
            if !DeviceStatus::from_bits_truncate(transport.status())
                .contains(DeviceStatus::FEATURES_OK)
            {
                return None;
            }
        } else {
            transport.set_driver_features(0);
        }

        let queue = Queue::new(transport.alloc_buffer(QUEUE_BUFFER_SIZE, QUEUE_ALIGN)?)?;
        let request = transport.alloc_buffer(REQUEST_BUFFER_SIZE, REQUEST_ALIGN)?;

        let max_size = transport.queue_max_size(0);
        if max_size < QUEUE_SIZE as u16 {
            return None;
        }
        let desc_phys = queue.phys_addr();
        transport.setup_queue(
            0,
            QUEUE_SIZE as u16,
            desc_phys,
            desc_phys + AVAIL_OFFSET as u64,
            desc_phys + USED_OFFSET as u64,
        );

        if modern {
            status |= DeviceStatus::DRIVER_OK;
        } else {
            status = DeviceStatus::ACKNOWLEDGE | DeviceStatus::DRIVER | DeviceStatus::DRIVER_OK;
        }
        transport.set_status(status.bits());

        let lo = transport.read_device_config_u32(0) as u64;
        let hi = transport.read_device_config_u32(4) as u64;
        let capacity = lo | (hi << 32);

        Some(Self {
            transport,
            queue,
            request,
            capacity,
        })
    }

    pub fn capacity_sectors(&self) -> u64 {
        self.capacity
    }

    pub fn read_sectors(&mut self, sector: u64, buf: &mut [u8]) -> Result<(), BlockError> {
        self.queue.check_ready()?;
        validate_request(sector, buf.len(), self.capacity)?;
        if buf.is_empty() {
            return Ok(());
        }
        self.submit(sector, buf.len(), true)?;
        self.request.copy_to_slice(DATA_OFFSET, buf);
        Ok(())
    }

    pub fn write_sectors(&mut self, sector: u64, buf: &[u8]) -> Result<(), BlockError> {
        self.queue.check_ready()?;
        validate_request(sector, buf.len(), self.capacity)?;
        if buf.is_empty() {
            return Ok(());
        }
        self.request.copy_from_slice(DATA_OFFSET, buf);
        self.submit(sector, buf.len(), false)
    }

    fn submit(&mut self, sector: u64, len: usize, is_read: bool) -> Result<(), BlockError> {
        let block_type = if is_read {
            VIRTIO_BLK_T_IN
        } else {
            VIRTIO_BLK_T_OUT
        };
        self.request.write_u32(HEADER_OFFSET, block_type);
        self.request.write_u32(HEADER_OFFSET + 4, 0);
        self.request.write_u64(HEADER_OFFSET + 8, sector);
        self.request.write_u8(STATUS_OFFSET, 0xFF);

        let header_phys = self.request.phys_addr();
        let data_phys = header_phys + DATA_OFFSET as u64;
        let status_phys = header_phys + STATUS_OFFSET as u64;

        let data_flags = if is_read {
            DescFlags::NEXT | DescFlags::WRITE
        } else {
            DescFlags::NEXT
        };
        self.queue
            .write_desc(0, header_phys, 16, DescFlags::NEXT, 1);
        self.queue
            .write_desc(1, data_phys, len as u32, data_flags, 2);
        self.queue
            .write_desc(2, status_phys, 1, DescFlags::WRITE, 0);

        self.queue.submit(0)?;
        self.transport.notify(0);
        self.queue.wait_used()?;

        if self.request.read_u8(STATUS_OFFSET) != 0 {
            return Err(BlockError::Io);
        }
        Ok(())
    }
}
