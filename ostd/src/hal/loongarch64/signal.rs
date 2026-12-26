//! LoongArch64 signal-frame parity stubs.

use crate::hal::signal::{SignalAltStack, SignalFrameState, SignalInfo};
use crate::mm::UserAddr;

use super::trap::TrapFrame;

/// Size of the fixed-size signal frame; unsupported on LoongArch64 until the
/// Linux `rt_sigframe` layout is implemented.
pub const RT_SIGFRAME_SIZE: usize = 0;
/// Byte offset from the signal-frame base to the `ucontext`.
pub const RT_SIGFRAME_UC_OFFSET: usize = 0;
/// Fixed user virtual address of the `rt_sigreturn` trampoline page.
pub const SIGRETURN_TRAMPOLINE_VA: UserAddr = UserAddr::from_usize(0x0000_003f_ffff_f000);
/// Machine code of the `rt_sigreturn` trampoline (`ori a7, zero, 139; syscall 0`).
pub const SIGRETURN_TRAMPOLINE_BYTES: &[u8] = &[0x0b, 0x2c, 0x82, 0x03, 0x00, 0x00, 0x2b, 0x00];

/// Encodes `frame` into a user signal frame; unsupported on LoongArch64.
pub fn encode_rt_sigframe(
    _frame: &TrapFrame,
    _info: SignalInfo,
    _mask: u64,
    _altstack: SignalAltStack,
) -> Option<[u8; RT_SIGFRAME_SIZE]> {
    None
}

/// Restores user signal-frame state; unsupported on LoongArch64.
pub fn decode_rt_sigframe(
    _bytes: &[u8; RT_SIGFRAME_SIZE],
    _frame: &mut TrapFrame,
) -> Option<SignalFrameState> {
    None
}
