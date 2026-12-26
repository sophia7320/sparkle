//! Minimal virtio-net device foundation: feature negotiation, queue setup, and
//! polling-mode packet submission and descriptor reclamation.

use crate::queue::{
    AVAIL_FLAGS_OFFSET, AVAIL_IDX_OFFSET, AVAIL_OFFSET, DescFlags, QUEUE_ALIGN, QUEUE_BUFFER_SIZE,
    QUEUE_SIZE, USED_FLAGS_OFFSET, USED_IDX_OFFSET, USED_OFFSET, avail_ring_offset, desc_offset,
    ring_slot, used_entry_offset,
};
use crate::transport::{DeviceStatus, DmaBuffer, RESET_TIMEOUT, Transport};

/// Virtio device type ID for a network device.
pub const DEVICE_TYPE_NET: u32 = 1;

/// Length in bytes of the virtio-net MAC address in device config space.
pub const MAC_SIZE: usize = 6;

/// Maximum packet payload size in bytes, excluding the virtio-net header.
pub const MAX_PACKET_SIZE: usize = 1536;

/// Number of receive packet buffers owned by the driver.
pub const RX_BUFFER_COUNT: usize = 4;

/// Number of transmit packet buffers owned by the driver.
pub const TX_BUFFER_COUNT: usize = 4;

/// Index of the receive queue in the virtio-net queue set.
const RECEIVE_QUEUE: u16 = 0;
/// Index of the transmit queue in the virtio-net queue set.
const TRANSMIT_QUEUE: u16 = 1;

const NET_HEADER_LEN_LEGACY: usize = 10;
const NET_HEADER_LEN_MODERN: usize = 12;
const PACKET_BUFFER_SIZE: usize = NET_HEADER_LEN_MODERN + MAX_PACKET_SIZE;
const PACKET_BUFFER_ALIGN: usize = 16;

const _: () = assert!(RX_BUFFER_COUNT <= QUEUE_SIZE);
const _: () = assert!(TX_BUFFER_COUNT <= QUEUE_SIZE);

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct NetFeatures: u64 {
        const MAC = 1 << 5;
        const STATUS = 1 << 16;
        const VERSION_1 = 1 << 32;
    }
}

/// Failure modes of the virtio-net packet queues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    /// A transmit closure returned zero or more than [`MAX_PACKET_SIZE`] bytes.
    InvalidArgument,
    /// Every transmit buffer is still owned by the device.
    QueueFull,
    /// A queue was poisoned by a used-ring protocol violation.
    Io,
}

/// Closure-based packet buffer handoff over a virtio-net device.
///
/// The device owns every DMA packet buffer and lends packet bytes to callers
/// only inside a closure. Queued receive buffers and transmit packets become
/// device-visible on [`PacketIo::flush`]. All operations are polling and
/// non-blocking, and fail with [`NetError`] when a queue is poisoned.
pub trait PacketIo {
    /// Lets `fill` write one packet into a zeroed [`MAX_PACKET_SIZE`]-byte
    /// staging buffer and returns the written length.
    ///
    /// The returned length must be in `1..=MAX_PACKET_SIZE`, else
    /// [`NetError::InvalidArgument`] is returned without queueing a packet.
    /// Completed transmit descriptors are reclaimed first; when none is free,
    /// `fill` is not called and [`NetError::QueueFull`] is returned. The
    /// packet is queued with a zeroed virtio-net header and is announced to
    /// the device by [`PacketIo::flush`].
    fn transmit<F>(&mut self, fill: F) -> Result<(), NetError>
    where
        F: FnOnce(&mut [u8]) -> usize;

    /// Polls the receive used ring and passes each completed packet to `handle`
    /// as a slice without the virtio-net header, returning how many packets
    /// were delivered.
    ///
    /// Each slice is at most [`MAX_PACKET_SIZE`] bytes and borrows a driver
    /// staging buffer that is valid only during the call. Each consumed
    /// receive buffer becomes reusable by [`PacketIo::refill_rx`] after the
    /// call.
    fn receive<F>(&mut self, handle: F) -> Result<usize, NetError>
    where
        F: FnMut(&[u8]);

    /// Posts every reusable receive buffer to the receive available ring and
    /// returns how many were posted.
    ///
    /// Posted buffers are announced to the device by [`PacketIo::flush`]. A
    /// poisoned queue returns [`NetError::Io`] without posting buffers.
    fn refill_rx(&mut self) -> Result<usize, NetError>;

    /// Reclaims completed transmit descriptors and returns how many buffers
    /// were freed.
    ///
    /// A poisoned queue returns [`NetError::Io`] without reclaiming buffers.
    fn reclaim_tx(&mut self) -> Result<usize, NetError>;

    /// Notifies the device of receive and transmit rings that received new
    /// available entries since the previous flush; poisoned queues are not
    /// notified.
    fn flush(&mut self);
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

/// Driver-owned virtqueue ring memory and split-ring bookkeeping state.
struct NetQueue<B: DmaBuffer> {
    buf: B,
    avail_idx: u16,
    last_used_idx: u16,
    pending_notify: bool,
    poisoned: bool,
}

impl<B: DmaBuffer> NetQueue<B> {
    fn new(mut buf: B) -> Self {
        buf.write_u16(AVAIL_OFFSET + AVAIL_FLAGS_OFFSET, 0);
        buf.write_u16(AVAIL_OFFSET + AVAIL_IDX_OFFSET, 0);
        buf.write_u16(USED_OFFSET + USED_FLAGS_OFFSET, 0);
        buf.write_u16(USED_OFFSET + USED_IDX_OFFSET, 0);
        Self {
            buf,
            avail_idx: 0,
            last_used_idx: 0,
            pending_notify: false,
            poisoned: false,
        }
    }

    fn phys_addr(&self) -> u64 {
        self.buf.phys_addr()
    }

    fn check_ready(&self) -> Result<(), NetError> {
        if self.poisoned {
            Err(NetError::Io)
        } else {
            Ok(())
        }
    }

    fn poison(&mut self) {
        self.poisoned = true;
        self.pending_notify = false;
    }

    fn write_desc(&mut self, index: usize, addr: u64, len: u32, flags: DescFlags) {
        let off = desc_offset(index);
        self.buf.write_u64(off, addr);
        self.buf.write_u32(off + 8, len);
        self.buf.write_u16(off + 12, flags.bits());
        self.buf.write_u16(off + 14, 0);
    }

    /// Publishes `head` in the available ring and advances `avail.idx`.
    fn post(&mut self, head: u16) {
        let slot = ring_slot(self.avail_idx);
        self.buf.write_u16(avail_ring_offset(slot), head);
        self.buf.fence();
        let next = self.avail_idx.wrapping_add(1);
        self.buf.write_u16(AVAIL_OFFSET + AVAIL_IDX_OFFSET, next);
        self.buf.fence();
        self.avail_idx = next;
        self.pending_notify = true;
    }

    /// Pops the oldest completed used entry, poisoning the queue on a jump.
    fn next_used(&mut self) -> Result<Option<(usize, usize)>, NetError> {
        self.check_ready()?;
        let used_idx = self.buf.read_u16(USED_OFFSET + USED_IDX_OFFSET);
        let pending = used_idx.wrapping_sub(self.last_used_idx);
        if pending == 0 {
            return Ok(None);
        }
        if usize::from(pending) > QUEUE_SIZE {
            self.poison();
            return Err(NetError::Io);
        }
        self.buf.fence();
        let slot = ring_slot(self.last_used_idx);
        let entry = used_entry_offset(slot);
        let raw_id = self.buf.read_u32(entry);
        let raw_len = self.buf.read_u32(entry + 4);
        self.last_used_idx = self.last_used_idx.wrapping_add(1);
        let (Ok(id), Ok(len)) = (usize::try_from(raw_id), usize::try_from(raw_len)) else {
            self.poison();
            return Err(NetError::Io);
        };
        if id >= QUEUE_SIZE {
            self.poison();
            return Err(NetError::Io);
        }
        Ok(Some((id, len)))
    }

    fn take_pending(&mut self) -> bool {
        let pending = self.pending_notify && !self.poisoned;
        self.pending_notify = false;
        pending
    }
}

/// Receive queue with a contiguous pool of device-writable packet buffers.
struct RxQueue<B: DmaBuffer> {
    ring: NetQueue<B>,
    pool: B,
    posted: [bool; RX_BUFFER_COUNT],
}

impl<B: DmaBuffer> RxQueue<B> {
    fn new(ring: NetQueue<B>, pool: B) -> Self {
        Self {
            ring,
            pool,
            posted: [false; RX_BUFFER_COUNT],
        }
    }

    fn refill(&mut self, hdr_len: usize) -> Result<usize, NetError> {
        self.ring.check_ready()?;
        let base = self.pool.phys_addr();
        let desc_len = (hdr_len + MAX_PACKET_SIZE) as u32;
        let mut count = 0;
        for (id, posted) in self.posted.iter_mut().enumerate() {
            if *posted {
                continue;
            }
            let addr = base + (id * PACKET_BUFFER_SIZE) as u64;
            self.ring.write_desc(id, addr, desc_len, DescFlags::WRITE);
            self.ring.post(id as u16);
            *posted = true;
            count += 1;
        }
        Ok(count)
    }

    fn receive<F>(
        &mut self,
        hdr_len: usize,
        staging: &mut [u8; MAX_PACKET_SIZE],
        mut handle: F,
    ) -> Result<usize, NetError>
    where
        F: FnMut(&[u8]),
    {
        let desc_len = hdr_len + MAX_PACKET_SIZE;
        let mut count = 0;
        while let Some((id, len)) = self.ring.next_used()? {
            if id >= RX_BUFFER_COUNT || !self.posted[id] || len < hdr_len || len > desc_len {
                self.ring.poison();
                return Err(NetError::Io);
            }
            let packet_len = len - hdr_len;
            let offset = id * PACKET_BUFFER_SIZE + hdr_len;
            self.pool.copy_to_slice(offset, &mut staging[..packet_len]);
            self.posted[id] = false;
            handle(&staging[..packet_len]);
            count += 1;
        }
        Ok(count)
    }
}

/// Transmit queue with a contiguous pool of device-readable packet buffers.
struct TxQueue<B: DmaBuffer> {
    ring: NetQueue<B>,
    pool: B,
    in_flight: [bool; TX_BUFFER_COUNT],
}

impl<B: DmaBuffer> TxQueue<B> {
    fn new(ring: NetQueue<B>, pool: B) -> Self {
        Self {
            ring,
            pool,
            in_flight: [false; TX_BUFFER_COUNT],
        }
    }

    fn free_slot(&self) -> Option<usize> {
        self.in_flight.iter().position(|busy| !*busy)
    }

    fn submit(&mut self, slot: usize, packet: &[u8], hdr_len: usize) -> Result<(), NetError> {
        self.ring.check_ready()?;
        let header = [0u8; NET_HEADER_LEN_MODERN];
        let offset = slot * PACKET_BUFFER_SIZE;
        self.pool.copy_from_slice(offset, &header[..hdr_len]);
        self.pool.copy_from_slice(offset + hdr_len, packet);
        let addr = self.pool.phys_addr() + offset as u64;
        self.ring.write_desc(
            slot,
            addr,
            (hdr_len + packet.len()) as u32,
            DescFlags::empty(),
        );
        self.ring.post(slot as u16);
        self.in_flight[slot] = true;
        Ok(())
    }

    fn reclaim(&mut self) -> Result<usize, NetError> {
        let mut count = 0;
        while let Some((id, _len)) = self.ring.next_used()? {
            if id >= TX_BUFFER_COUNT || !self.in_flight[id] {
                self.ring.poison();
                return Err(NetError::Io);
            }
            self.in_flight[id] = false;
            count += 1;
        }
        Ok(count)
    }
}

/// Virtio-net device with negotiated features, both data queues configured,
/// and driver-owned packet buffer pools.
///
/// The device negotiates only `NetFeatures::MAC`, `NetFeatures::STATUS`, and
/// (for modern transports) `NetFeatures::VERSION_1`; checksum offload, GSO,
/// multiqueue, and mergeable receive buffers are not negotiated. Each packet
/// occupies one descriptor and is prefixed by the 10-byte legacy or 12-byte
/// modern virtio-net header. Packet I/O is provided by the [`PacketIo`]
/// implementation over [`RX_BUFFER_COUNT`] receive and [`TX_BUFFER_COUNT`]
/// transmit buffers of up to [`MAX_PACKET_SIZE`] payload bytes.
pub struct VirtioNet<T: Transport> {
    transport: T,
    rx: RxQueue<T::Buffer>,
    tx: TxQueue<T::Buffer>,
    mac: Option<[u8; MAC_SIZE]>,
    hdr_len: usize,
}

impl<T: Transport> VirtioNet<T> {
    /// Initializes the device, negotiates features, and configures both data
    /// queues; returns `None` when reset, negotiation, or queue setup fails.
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

        let rx_ring = Self::configure_queue(&mut transport, RECEIVE_QUEUE)?;
        let rx_pool =
            transport.alloc_buffer(RX_BUFFER_COUNT * PACKET_BUFFER_SIZE, PACKET_BUFFER_ALIGN)?;
        let rx = RxQueue::new(rx_ring, rx_pool);

        let tx_ring = Self::configure_queue(&mut transport, TRANSMIT_QUEUE)?;
        let tx_pool =
            transport.alloc_buffer(TX_BUFFER_COUNT * PACKET_BUFFER_SIZE, PACKET_BUFFER_ALIGN)?;
        let tx = TxQueue::new(tx_ring, tx_pool);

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

        let hdr_len = if modern {
            NET_HEADER_LEN_MODERN
        } else {
            NET_HEADER_LEN_LEGACY
        };
        let mut net = Self {
            transport,
            rx,
            tx,
            mac,
            hdr_len,
        };
        net.refill_rx().ok()?;
        net.flush();
        Some(net)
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

impl<T: Transport> PacketIo for VirtioNet<T> {
    fn transmit<F>(&mut self, fill: F) -> Result<(), NetError>
    where
        F: FnOnce(&mut [u8]) -> usize,
    {
        self.tx.reclaim()?;
        let Some(slot) = self.tx.free_slot() else {
            return Err(NetError::QueueFull);
        };
        let mut staging = [0u8; MAX_PACKET_SIZE];
        let len = fill(&mut staging);
        if len == 0 || len > MAX_PACKET_SIZE {
            return Err(NetError::InvalidArgument);
        }
        self.tx.submit(slot, &staging[..len], self.hdr_len)
    }

    fn receive<F>(&mut self, handle: F) -> Result<usize, NetError>
    where
        F: FnMut(&[u8]),
    {
        let mut staging = [0u8; MAX_PACKET_SIZE];
        self.rx.receive(self.hdr_len, &mut staging, handle)
    }

    fn refill_rx(&mut self) -> Result<usize, NetError> {
        self.rx.refill(self.hdr_len)
    }

    fn reclaim_tx(&mut self) -> Result<usize, NetError> {
        self.tx.reclaim()
    }

    fn flush(&mut self) {
        if self.rx.ring.take_pending() {
            self.transport.notify(RECEIVE_QUEUE);
        }
        if self.tx.ring.take_pending() {
            self.transport.notify(TRANSMIT_QUEUE);
        }
    }
}
