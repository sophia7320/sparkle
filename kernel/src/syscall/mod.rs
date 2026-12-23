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

#[cfg(target_arch = "riscv64")]
pub fn read_user_cstring(
    addr: ostd::mm::UserAddr,
) -> Option<alloc::string::String> {
    use alloc::string::String;
    use ostd::mm::MemoryAddr;
    let mut bytes = alloc::vec::Vec::new();
    for offset in 0..256usize {
        let mut byte = [0u8; 1];
        let va = addr.checked_add(offset)?;
        if !ostd::mm::copy_from_user(va, &mut byte) {
            return None;
        }
        if byte[0] == 0 {
            return String::from_utf8(bytes).ok();
        }
        bytes.push(byte[0]);
    }
    None
}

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

/// C-ABI entry called from the architecture trap handler.
#[unsafe(no_mangle)]
pub extern "C" fn sparkle_syscall_dispatch(
    num: usize,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
    a5: usize,
) -> isize {
    let args = SyscallArgs {
        args: [a0, a1, a2, a3, a4, a5],
    };
    dispatch(num as u16, &args)
}
