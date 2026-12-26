//! Hardware drivers built on top of `ostd` primitives.

pub mod virtio;

pub use virtio::{BlockError, SECTOR_SIZE, VirtioBlk, VirtioNet, probe_block, probe_net};
