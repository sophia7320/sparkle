//! Task and process management subsystem.

pub mod api;

mod elf;
pub(crate) mod process;
mod init;

pub use init::run_init;
