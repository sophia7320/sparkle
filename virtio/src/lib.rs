#![no_std]

mod blk;
mod net;
mod queue;
mod state;
mod transport;

pub use blk::{BlockError, MAX_REQUEST_BYTES, SECTOR_SIZE, VirtioBlk};
pub use net::{
    DEVICE_TYPE_NET, MAC_SIZE, MAX_PACKET_SIZE, NetError, NetFeatures, PacketIo, RX_BUFFER_COUNT,
    TX_BUFFER_COUNT, VirtioNet,
};
pub use transport::{DmaBuffer, Transport};
