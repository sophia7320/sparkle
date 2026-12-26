//! Hardware abstraction facade for kernel subsystems.

pub use ostd::hal::{CLONE_CHILD_TID_ARG, CLONE_TLS_ARG, USER_MODE_SUPPORTED, exit, ram_range};

pub mod api;
