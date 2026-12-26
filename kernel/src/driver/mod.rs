//! Hardware drivers built on top of `ostd` primitives.

pub mod virtio;

pub use virtio::{
    BlockError, MAX_PACKET_SIZE, NetError, PacketIo, RX_BUFFER_COUNT, SECTOR_SIZE, TX_BUFFER_COUNT,
    VirtioBlk, VirtioNet, probe_block, probe_net,
};
