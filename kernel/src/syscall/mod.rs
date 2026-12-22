//! System call subsystem and handler dispatch.

pub mod api;

pub use sparkle_syscall_macros::syscall_api;
#[allow(unused_imports)]
pub use sparkle_syscall_macros::syscall;

/// Arguments passed to a syscall handler.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub struct SyscallArgs {
    pub args: [usize; 6],
}

pub type SyscallResult = isize;
pub const ENOSYS: SyscallResult = -38;

/// Dispatches a syscall number to the subsystem API modules.
#[allow(dead_code)]
pub fn dispatch(num: u16, args: &SyscallArgs) -> SyscallResult {
    if let Some(result) = crate::fs::api::dispatch(num, args) {
        return result;
    }
    if let Some(result) = crate::mm::api::dispatch(num, args) {
        return result;
    }
    if let Some(result) = crate::task::api::dispatch(num, args) {
        return result;
    }
    if let Some(result) = crate::hal::api::dispatch(num, args) {
        return result;
    }
    if let Some(result) = crate::sync::api::dispatch(num, args) {
        return result;
    }
    if let Some(result) = crate::syscall::api::dispatch(num, args) {
        return result;
    }
    ENOSYS
}
