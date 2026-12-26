//! Hardware-independent virtio transport and DMA interfaces.

/// Maximum polling iterations when waiting for a device reset.
pub(crate) const RESET_TIMEOUT: u32 = 1 << 20;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct DeviceStatus: u8 {
        const ACKNOWLEDGE = 1;
        const DRIVER = 2;
        const DRIVER_OK = 4;
        const FEATURES_OK = 8;
    }
}

/// A page-aligned DMA region with volatile device-visible access.
pub trait DmaBuffer {
    fn phys_addr(&self) -> u64;
    fn len(&self) -> usize;

    fn read_u8(&self, offset: usize) -> u8;
    fn read_u16(&self, offset: usize) -> u16;
    fn read_u32(&self, offset: usize) -> u32;
    fn read_u64(&self, offset: usize) -> u64;

    fn write_u8(&mut self, offset: usize, value: u8);
    fn write_u16(&mut self, offset: usize, value: u16);
    fn write_u32(&mut self, offset: usize, value: u32);
    fn write_u64(&mut self, offset: usize, value: u64);

    fn copy_to_slice(&self, offset: usize, dst: &mut [u8]);
    fn copy_from_slice(&mut self, offset: usize, src: &[u8]);

    /// Orders memory accesses between the CPU and the device.
    fn fence(&self);
}

/// Register-level interface to a virtio device (one queue, polling mode).
pub trait Transport {
    type Buffer: DmaBuffer;

    /// Allocates a DMA buffer for queue or request memory.
    fn alloc_buffer(&self, size: usize, align: usize) -> Option<Self::Buffer>;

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
        desc_phys: u64,
        avail_phys: u64,
        used_phys: u64,
    );

    fn notify(&mut self, queue: u16);

    /// Reads a 32-bit device config field (capacity is read as two u32s).
    fn read_device_config_u32(&self, offset: usize) -> u32;
}
