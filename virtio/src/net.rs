//! Minimal virtio-net device foundation: feature negotiation and queue setup.

use crate::queue::{
    AVAIL_FLAGS_OFFSET, AVAIL_IDX_OFFSET, AVAIL_OFFSET, QUEUE_ALIGN, QUEUE_BUFFER_SIZE, QUEUE_SIZE,
    USED_FLAGS_OFFSET, USED_IDX_OFFSET, USED_OFFSET,
};
use crate::transport::{DeviceStatus, DmaBuffer, RESET_TIMEOUT, Transport};

/// Virtio device type ID for a network device.
pub const DEVICE_TYPE_NET: u32 = 1;

/// Length in bytes of the virtio-net MAC address in device config space.
pub const MAC_SIZE: usize = 6;

/// Index of the receive queue in the virtio-net queue set.
const RECEIVE_QUEUE: u16 = 0;
/// Index of the transmit queue in the virtio-net queue set.
const TRANSMIT_QUEUE: u16 = 1;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct NetFeatures: u64 {
        const MAC = 1 << 5;
        const STATUS = 1 << 16;
        const VERSION_1 = 1 << 32;
    }
}

/// Computes driver features from the device feature bits.
///
/// Returns `None` when a modern device does not offer `VERSION_1`.
pub(crate) fn negotiate_features(device_features: u64, modern: bool) -> Option<u64> {
    let device = NetFeatures::from_bits_truncate(device_features);
    if modern && !device.contains(NetFeatures::VERSION_1) {
        return None;
    }
    let mut driver = device.intersection(NetFeatures::MAC | NetFeatures::STATUS);
    if modern {
        driver |= NetFeatures::VERSION_1;
    }
    Some(driver.bits())
}

/// Decodes the MAC address from the two little-endian device config words.
pub(crate) fn decode_mac(lo: u32, hi: u32) -> [u8; MAC_SIZE] {
    let head = lo.to_le_bytes();
    let tail = hi.to_le_bytes();
    [head[0], head[1], head[2], head[3], tail[0], tail[1]]
}

/// Driver-owned virtqueue memory and ring bookkeeping state.
struct NetQueue<B: DmaBuffer> {
    buf: B,
}

impl<B: DmaBuffer> NetQueue<B> {
    fn new(mut buf: B) -> Self {
        buf.write_u16(AVAIL_OFFSET + AVAIL_FLAGS_OFFSET, 0);
        buf.write_u16(AVAIL_OFFSET + AVAIL_IDX_OFFSET, 0);
        buf.write_u16(USED_OFFSET + USED_FLAGS_OFFSET, 0);
        buf.write_u16(USED_OFFSET + USED_IDX_OFFSET, 0);
        Self { buf }
    }

    fn phys_addr(&self) -> u64 {
        self.buf.phys_addr()
    }
}

/// Virtio-net device with negotiated features and both data queues configured.
///
/// Feature negotiation follows the standard virtio handshake and sets up the
/// receive and transmit queues; packet I/O is not implemented yet, so the
/// transport and queue buffers are kept alive for future requests.
pub struct VirtioNet<T: Transport> {
    #[allow(dead_code)]
    transport: T,
    #[allow(dead_code)]
    rx: NetQueue<T::Buffer>,
    #[allow(dead_code)]
    tx: NetQueue<T::Buffer>,
    mac: Option<[u8; MAC_SIZE]>,
}

impl<T: Transport> VirtioNet<T> {
    pub fn new(mut transport: T) -> Option<Self> {
        transport.reset();
        if !(0..RESET_TIMEOUT).any(|_| transport.status() == 0) {
            return None;
        }

        let mut status = DeviceStatus::ACKNOWLEDGE | DeviceStatus::DRIVER;
        transport.set_status(status.bits());

        let modern = transport.is_modern();
        let driver_features = negotiate_features(transport.device_features(), modern)?;
        transport.set_driver_features(driver_features);
        if modern {
            status |= DeviceStatus::FEATURES_OK;
            transport.set_status(status.bits());
            if !DeviceStatus::from_bits_truncate(transport.status())
                .contains(DeviceStatus::FEATURES_OK)
            {
                return None;
            }
        }

        let rx = Self::configure_queue(&mut transport, RECEIVE_QUEUE)?;
        let tx = Self::configure_queue(&mut transport, TRANSMIT_QUEUE)?;

        status = if modern {
            status | DeviceStatus::DRIVER_OK
        } else {
            DeviceStatus::ACKNOWLEDGE | DeviceStatus::DRIVER | DeviceStatus::DRIVER_OK
        };
        transport.set_status(status.bits());

        let mac = NetFeatures::from_bits_truncate(driver_features)
            .contains(NetFeatures::MAC)
            .then(|| {
                decode_mac(
                    transport.read_device_config_u32(0),
                    transport.read_device_config_u32(4),
                )
            });

        Some(Self {
            transport,
            rx,
            tx,
            mac,
        })
    }

    fn configure_queue(transport: &mut T, index: u16) -> Option<NetQueue<T::Buffer>> {
        let queue = NetQueue::new(transport.alloc_buffer(QUEUE_BUFFER_SIZE, QUEUE_ALIGN)?);
        if transport.queue_max_size(index) < QUEUE_SIZE as u16 {
            return None;
        }
        let base = queue.phys_addr();
        transport.setup_queue(
            index,
            QUEUE_SIZE as u16,
            base,
            base + AVAIL_OFFSET as u64,
            base + USED_OFFSET as u64,
        );
        Some(queue)
    }

    /// Returns the device MAC address when the device offered `NetFeatures::MAC`.
    pub fn mac_address(&self) -> Option<[u8; MAC_SIZE]> {
        self.mac
    }
}
