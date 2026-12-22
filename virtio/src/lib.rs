#![no_std]

mod blk;
mod queue;
mod state;
mod transport;

pub use blk::{BlockError, SECTOR_SIZE, VirtioBlk};

/// Probes and initializes the first virtio-blk device.
pub fn probe_block() -> Option<VirtioBlk> {
    let transport = transport::probe_transport()?;
    VirtioBlk::new(transport)
}
