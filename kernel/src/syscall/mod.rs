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

/// Linux-compatible syscall error numbers.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(isize)]
pub enum Errno {
    ENOENT = 2,
    EBADF = 9,
    ECHILD = 10,
    ENOMEM = 12,
    EFAULT = 14,
    EEXIST = 17,
    ENOTDIR = 20,
    EINVAL = 22,
    EMFILE = 24,
    ERANGE = 34,
    ENOSYS = 38,
}

impl Errno {
    /// Converts an error number into the negative value used by the syscall ABI.
    pub const fn as_isize(self) -> isize {
        -(self as isize)
    }
}

pub type SyscallResult = Result<isize, Errno>;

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
        crate::mm::copy_from_user(va, &mut byte).ok()?;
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
    Err(Errno::ENOSYS)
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
    let Ok(num) = u16::try_from(num) else {
        return Errno::ENOSYS.as_isize();
    };
    match dispatch(num, &args) {
        Ok(value) => value,
        Err(err) => err.as_isize(),
    }
}
