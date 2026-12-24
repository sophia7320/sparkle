//! Hardware drivers built on top of `ostd` primitives.

pub mod virtio;

pub use virtio::{BlockError, SECTOR_SIZE, VirtioBlk, probe_block};
