use ostd::dma::DmaBuffer;
use vstd::prelude::*;

use crate::queue::{
    Queue, AVAIL_OFFSET, QUEUE_SIZE, USED_OFFSET, VRING_DESC_F_NEXT, VRING_DESC_F_WRITE,
};
use crate::transport::{DeviceTransport, Transport};

verus! {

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

/// Request buffer regions do not overlap and fit within 8 KiB.
pub(crate) proof fn request_layout_bounds()
    ensures
        HEADER_OFFSET + 16 <= DATA_OFFSET,
        DATA_OFFSET + MAX_REQUEST_BYTES <= STATUS_OFFSET,
        STATUS_OFFSET + 1 <= REQUEST_BUFFER_SIZE,
{
}

/// Validates a sector request against the driver limits and device capacity.
pub(crate) fn validate_request(sector: u64, len: usize, capacity: u64) -> (r: Result<(), BlockError>)
    ensures
        match r {
            Ok(()) => len == 0 || (
                len % SECTOR_SIZE == 0
                && len <= MAX_REQUEST_BYTES
                && sector <= u64::MAX - (len / SECTOR_SIZE) as u64
                && sector + (len / SECTOR_SIZE) as u64 <= capacity
            ),
            Err(BlockError::InvalidArgument) => {
                len != 0 && (len % SECTOR_SIZE != 0 || len > MAX_REQUEST_BYTES)
            },
            Err(BlockError::OutOfRange) => {
                len != 0 && len % SECTOR_SIZE == 0 && len <= MAX_REQUEST_BYTES
                    && (sector > u64::MAX - (len / SECTOR_SIZE) as u64
                        || sector + (len / SECTOR_SIZE) as u64 > capacity)
            },
            Err(_) => false,
        },
{
    if len == 0 {
        return Ok(());
    }
    if len % SECTOR_SIZE != 0 || len > MAX_REQUEST_BYTES {
        return Err(BlockError::InvalidArgument);
    }
    let count = (len / SECTOR_SIZE) as u64;
    if sector > u64::MAX - count {
        return Err(BlockError::OutOfRange);
    }
    if sector + count > capacity {
        return Err(BlockError::OutOfRange);
    }
    Ok(())
}

} // verus!

const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_T_OUT: u32 = 1;

const RESET_TIMEOUT: u32 = 1 << 20;

pub struct VirtioBlk {
    transport: DeviceTransport,
    queue: Queue,
    request: DmaBuffer,
    capacity: u64,
}

impl VirtioBlk {
    pub(crate) fn new(mut transport: DeviceTransport) -> Option<Self> {
        transport.reset();
        let mut reset_done = false;
        for _ in 0..RESET_TIMEOUT {
            if transport.status() == 0 {
                reset_done = true;
                break;
            }
        }
        if !reset_done {
            return None;
        }

        transport.set_status(0x3);

        let modern = transport.is_modern();
        let dev_features = transport.device_features();
        if modern {
            if dev_features & (1u64 << 32) == 0 {
                return None;
            }
            transport.set_driver_features(1u64 << 32);
            transport.set_status(0x3 | 0x8);
            if transport.status() & 0x8 == 0 {
                return None;
            }
        } else {
            transport.set_driver_features(0);
        }

        let queue = Queue::new()?;
        let request = DmaBuffer::alloc(REQUEST_BUFFER_SIZE, REQUEST_ALIGN)?;

        let max_size = transport.queue_max_size(0);
        if max_size < QUEUE_SIZE as u16 {
            return None;
        }
        let desc_phys = queue.phys_addr();
        transport.setup_queue(
            0,
            QUEUE_SIZE as u16,
            desc_phys,
            desc_phys + AVAIL_OFFSET,
            desc_phys + USED_OFFSET,
        );

        if modern {
            transport.set_status(0xF);
        } else {
            transport.set_status(0x7);
        }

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
        let data_phys = header_phys + DATA_OFFSET;
        let status_phys = header_phys + STATUS_OFFSET;

        let data_flags = if is_read {
            VRING_DESC_F_NEXT | VRING_DESC_F_WRITE
        } else {
            VRING_DESC_F_NEXT
        };
        self.queue
            .write_desc(0, header_phys, 16, VRING_DESC_F_NEXT, 1);
        self.queue
            .write_desc(1, data_phys, len as u32, data_flags, 2);
        self.queue
            .write_desc(2, status_phys, 1, VRING_DESC_F_WRITE, 0);

        self.queue.submit(0)?;
        self.transport.notify(0);
        self.queue.wait_used()?;

        if self.request.read_u8(STATUS_OFFSET) != 0 {
            return Err(BlockError::Io);
        }
        Ok(())
    }
}
