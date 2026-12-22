use ostd::dma::DmaBuffer;
use ostd::sync::fence;
use vstd::prelude::*;

use crate::blk::BlockError;
use crate::state::{begin, classify_used, finish, is_idle, BlkState, Outcome, UsedOutcome};

verus! {

/// Fixed queue size used by the driver.
pub(crate) const QUEUE_SIZE: usize = 16;

/// Byte offset of the descriptor table within the queue page.
pub(crate) const DESC_OFFSET: usize = 0;
/// Byte offset of the available ring within the queue page.
pub(crate) const AVAIL_OFFSET: usize = 256;
/// Byte offset of the used ring within the queue buffer.
pub(crate) const USED_OFFSET: usize = 4096;

pub(crate) const DESC_SIZE: usize = 16;
pub(crate) const AVAIL_RING_OFFSET: usize = 4;
pub(crate) const AVAIL_IDX_OFFSET: usize = 2;
pub(crate) const AVAIL_FLAGS_OFFSET: usize = 0;
pub(crate) const USED_RING_OFFSET: usize = 4;
pub(crate) const USED_IDX_OFFSET: usize = 2;
pub(crate) const USED_FLAGS_OFFSET: usize = 0;

pub(crate) const VRING_DESC_F_NEXT: u16 = 1;
pub(crate) const VRING_DESC_F_WRITE: u16 = 2;

pub(crate) const QUEUE_BUFFER_SIZE: usize = 8192;
pub(crate) const QUEUE_ALIGN: usize = 4096;

/// Queue regions do not overlap and fit within the 8 KiB queue buffer.
pub(crate) proof fn layout_bounds()
    ensures
        DESC_OFFSET + QUEUE_SIZE * DESC_SIZE <= AVAIL_OFFSET,
        AVAIL_OFFSET + AVAIL_RING_OFFSET + QUEUE_SIZE * 2 <= USED_OFFSET,
        USED_OFFSET % 4 == 0,
        USED_OFFSET + USED_RING_OFFSET + QUEUE_SIZE * 8 <= QUEUE_BUFFER_SIZE,
{
}

/// Ring slot for a monotonically increasing index.
pub(crate) fn ring_slot(idx: u16) -> (slot: usize)
    ensures
        slot < QUEUE_SIZE,
{
    (idx as usize) % QUEUE_SIZE
}

/// Byte offset of descriptor `index` inside the queue buffer.
pub(crate) fn desc_offset(index: usize) -> (off: usize)
    requires
        index < QUEUE_SIZE,
    ensures
        off == DESC_OFFSET + index * DESC_SIZE,
        off + DESC_SIZE <= AVAIL_OFFSET,
{
    DESC_OFFSET + index * DESC_SIZE
}

/// Byte offset of `avail.ring[slot]` inside the queue buffer.
pub(crate) fn avail_ring_offset(slot: usize) -> (off: usize)
    requires
        slot < QUEUE_SIZE,
    ensures
        off == AVAIL_OFFSET + AVAIL_RING_OFFSET + slot * 2,
        off + 2 <= USED_OFFSET,
{
    AVAIL_OFFSET + AVAIL_RING_OFFSET + slot * 2
}

/// Byte offset of `used.ring[slot]` inside the queue buffer.
pub(crate) fn used_entry_offset(slot: usize) -> (off: usize)
    requires
        slot < QUEUE_SIZE,
    ensures
        off == USED_OFFSET + USED_RING_OFFSET + slot * 8,
        off + 8 <= QUEUE_BUFFER_SIZE,
{
    USED_OFFSET + USED_RING_OFFSET + slot * 8
}

} // verus!

/// Split virtqueue memory and its software bookkeeping indices.
pub(crate) struct Queue {
    buf: DmaBuffer,
    avail_idx: u16,
    last_used_idx: u16,
    state: BlkState,
}

impl Queue {
    pub(crate) fn new() -> Option<Self> {
        let mut buf = DmaBuffer::alloc(QUEUE_BUFFER_SIZE, QUEUE_ALIGN)?;
        buf.write_u16(AVAIL_OFFSET + AVAIL_FLAGS_OFFSET, 0);
        buf.write_u16(AVAIL_OFFSET + AVAIL_IDX_OFFSET, 0);
        buf.write_u16(USED_OFFSET + USED_FLAGS_OFFSET, 0);
        buf.write_u16(USED_OFFSET + USED_IDX_OFFSET, 0);
        Some(Self {
            buf,
            avail_idx: 0,
            last_used_idx: 0,
            state: BlkState::Idle,
        })
    }

    pub(crate) fn check_ready(&self) -> Result<(), BlockError> {
        if is_idle(self.state) {
            Ok(())
        } else {
            Err(BlockError::Io)
        }
    }

    pub(crate) fn phys_addr(&self) -> usize {
        self.buf.phys_addr()
    }

    pub(crate) fn write_desc(
        &mut self,
        index: usize,
        addr: usize,
        len: u32,
        flags: u16,
        next: u16,
    ) {
        let off = desc_offset(index);
        self.buf.write_u64(off, addr as u64);
        self.buf.write_u32(off + 8, len);
        self.buf.write_u16(off + 12, flags);
        self.buf.write_u16(off + 14, next);
    }

    /// Publishes `head` in the available ring and advances `avail.idx`.
    pub(crate) fn submit(&mut self, head: u16) -> Result<(), BlockError> {
        let Some(next_state) = begin(self.state) else {
            return Err(BlockError::Io);
        };
        self.state = next_state;
        let slot = ring_slot(self.avail_idx);
        let off = avail_ring_offset(slot);
        self.buf.write_u16(off, head);
        fence();
        let next = self.avail_idx.wrapping_add(1);
        self.buf.write_u16(AVAIL_OFFSET + AVAIL_IDX_OFFSET, next);
        fence();
        self.avail_idx = next;
        Ok(())
    }

    /// Waits for the single in-flight request to complete and validates its id.
    pub(crate) fn wait_used(&mut self) -> Result<(), BlockError> {
        let mut done = false;
        for _ in 0..(1u32 << 24) {
            if self.buf.read_u16(USED_OFFSET + USED_IDX_OFFSET) != self.last_used_idx {
                done = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !done {
            self.state = finish(self.state, Outcome::Timeout);
            return Err(BlockError::Timeout);
        }
        fence();
        let used_idx = self.buf.read_u16(USED_OFFSET + USED_IDX_OFFSET);
        let expected = self.last_used_idx.wrapping_add(1);
        let entry_id = if used_idx == expected {
            let slot = ring_slot(self.last_used_idx);
            let entry = used_entry_offset(slot);
            let _len = self.buf.read_u32(entry + 4);
            self.buf.read_u32(entry)
        } else {
            0
        };
        match classify_used(used_idx, self.last_used_idx, entry_id) {
            UsedOutcome::Valid => {
                self.last_used_idx = expected;
                self.state = finish(self.state, Outcome::Completed);
                Ok(())
            }
            UsedOutcome::BadId => {
                self.last_used_idx = expected;
                self.state = finish(self.state, Outcome::ProtocolViolation);
                Err(BlockError::Io)
            }
            UsedOutcome::Jump => {
                self.last_used_idx = used_idx;
                self.state = finish(self.state, Outcome::ProtocolViolation);
                Err(BlockError::Io)
            }
        }
    }
}
