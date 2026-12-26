//! Task and process management subsystem.

pub mod api;

mod elf;
mod init;
pub(crate) mod process;

pub use init::run_init;
