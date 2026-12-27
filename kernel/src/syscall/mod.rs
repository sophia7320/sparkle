//! System call subsystem and handler dispatch.

pub mod api;

#[allow(unused_imports)]
pub use sparkle_syscall_macros::syscall;
pub use sparkle_syscall_macros::syscall_api;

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
    EPERM = 1,
    ENOENT = 2,
    ESRCH = 3,
    EINTR = 4,
    ENOEXEC = 8,
    EBADF = 9,
    ECHILD = 10,
    EAGAIN = 11,
    ENOMEM = 12,
    EFAULT = 14,
    EEXIST = 17,
    ENOTDIR = 20,
    EINVAL = 22,
    EMFILE = 24,
    ENOTTY = 25,
    EPIPE = 32,
    ERANGE = 34,
    ENOSYS = 38,
    ETIMEDOUT = 110,
    EPROTONOSUPPORT = 93,
    EOPNOTSUPP = 95,
    EAFNOSUPPORT = 97,
    EADDRINUSE = 98,
    EADDRNOTAVAIL = 99,
    ECONNRESET = 104,
    EISCONN = 106,
    ENOTCONN = 107,
    ECONNREFUSED = 111,
    EINPROGRESS = 115,
    ENOTSOCK = 88,
    EDESTADDRREQ = 89,
    EMSGSIZE = 90,
}

impl Errno {
    /// Converts an error number into the negative value used by the syscall ABI.
    pub const fn as_isize(self) -> isize {
        -(self as isize)
    }
}

pub type SyscallResult = Result<isize, Errno>;

pub fn read_user_cstring(addr: ostd::mm::UserAddr) -> Option<alloc::string::String> {
    use alloc::string::String;
    use ostd::mm::{MemoryAddr, PAGE_SIZE};
    let mut bytes = alloc::vec::Vec::new();
    let mut offset = 0usize;
    let mut chunk = [0u8; 256];
    while offset < 256 {
        let va = addr.checked_add(offset)?;
        let page_off = va.as_usize() & (PAGE_SIZE - 1);
        let len = core::cmp::min(256 - offset, PAGE_SIZE - page_off);
        crate::mm::copy_from_user(va, &mut chunk[..len]).ok()?;
        if let Some(end) = chunk[..len].iter().position(|&byte| byte == 0) {
            bytes.extend_from_slice(&chunk[..end]);
            return String::from_utf8(bytes).ok();
        }
        bytes.extend_from_slice(&chunk[..len]);
        offset += len;
    }
    None
}

/// Reads a NULL-terminated user string array (`argv` or `envp`) into owned strings.
pub fn read_user_string_array(
    addr: ostd::mm::UserAddr,
) -> Option<alloc::vec::Vec<alloc::string::String>> {
    use alloc::vec::Vec;
    use ostd::mm::MemoryAddr;
    if addr.as_usize() == 0 {
        return Some(Vec::new());
    }
    let mut strings = Vec::new();
    for index in 0..256usize {
        let mut raw = [0u8; 8];
        let slot = addr.checked_add(index * 8)?;
        crate::mm::copy_from_user(slot, &mut raw).ok()?;
        let pointer = u64::from_le_bytes(raw) as usize;
        if pointer == 0 {
            return Some(strings);
        }
        strings.push(read_user_cstring(ostd::mm::UserAddr::from_usize(pointer))?);
    }
    None
}

/// Dispatches a syscall number to the subsystem API modules.
#[allow(dead_code)]
pub fn dispatch(num: u16, args: &SyscallArgs) -> SyscallResult {
    crate::fs::api::dispatch(num, args)
        .or_else(|| crate::net::api::dispatch(num, args))
        .or_else(|| crate::mm::api::dispatch(num, args))
        .or_else(|| crate::task::api::dispatch(num, args))
        .or_else(|| crate::hal::api::dispatch(num, args))
        .or_else(|| crate::sync::api::dispatch(num, args))
        .or_else(|| crate::syscall::api::dispatch(num, args))
        .ok_or(Errno::ENOSYS)?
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
