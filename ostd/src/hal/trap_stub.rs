//! Trap-frame stub for targets without user-mode trap support.

use crate::hal::signal::{SignalAltStack, SignalFrameState, SignalInfo};
use crate::mm::UserAddr;

/// Size of the fixed-size signal frame; unsupported without user-mode traps.
pub const RT_SIGFRAME_SIZE: usize = 0;
/// Byte offset from the signal-frame base to the `ucontext`.
pub const RT_SIGFRAME_UC_OFFSET: usize = 0;
/// Fixed user virtual address of the `rt_sigreturn` trampoline page.
pub const SIGRETURN_TRAMPOLINE_VA: UserAddr = UserAddr::from_usize(0);
/// Machine code of the `rt_sigreturn` trampoline.
pub const SIGRETURN_TRAMPOLINE_BYTES: &[u8] = &[];

/// Encodes `frame` into a user signal frame; unsupported without user-mode traps.
pub fn encode_rt_sigframe(
    _frame: &TrapFrame,
    _info: SignalInfo,
    _mask: u64,
    _altstack: SignalAltStack,
) -> Option<[u8; RT_SIGFRAME_SIZE]> {
    None
}

/// Restores user signal-frame state; unsupported without user-mode traps.
pub fn decode_rt_sigframe(
    _bytes: &[u8; RT_SIGFRAME_SIZE],
    _frame: &mut TrapFrame,
) -> Option<SignalFrameState> {
    None
}

/// Saved user register context.
///
/// Targets without a trap implementation expose the same API so kernel code
/// stays architecture-independent.
#[derive(Clone, Copy, Default)]
pub struct TrapFrame;

impl TrapFrame {
    pub fn is_syscall(&self) -> bool {
        false
    }

    pub fn is_write_page_fault(&self) -> bool {
        false
    }

    pub fn is_timer_interrupt(&self) -> bool {
        false
    }

    pub fn syscall_number(&self) -> usize {
        0
    }

    pub fn syscall_args(&self) -> [usize; 6] {
        [0; 6]
    }

    pub fn set_syscall_return(&mut self, _value: isize) {}

    pub fn syscall_arg(&self, _index: usize) -> Option<usize> {
        None
    }

    pub fn set_syscall_arg(&mut self, _index: usize, _value: usize) -> bool {
        false
    }

    pub fn reg(&self, _index: usize) -> Option<usize> {
        None
    }

    pub fn set_reg(&mut self, _index: usize, _value: usize) -> bool {
        false
    }

    pub fn sp(&self) -> UserAddr {
        UserAddr::from_usize(0)
    }

    pub fn set_sp(&mut self, _sp: UserAddr) {}

    pub fn ra(&self) -> UserAddr {
        UserAddr::from_usize(0)
    }

    pub fn set_ra(&mut self, _ra: UserAddr) {}

    pub fn set_sepc(&mut self, _pc: UserAddr) {}

    pub fn set_user_interrupts_enabled(&mut self, _enabled: bool) {}

    pub fn advance_sepc(&mut self, _bytes: usize) {}

    pub fn rewind_sepc(&mut self, _bytes: usize) {}

    pub fn set_tls(&mut self, _tls: usize) {}

    pub fn fork_child(&self, _new_sp: Option<UserAddr>) -> Self {
        *self
    }

    pub fn reset_user(&mut self, _entry: UserAddr, _stack_pointer: UserAddr) {}

    pub fn cause(&self) -> usize {
        0
    }

    pub fn sepc(&self) -> UserAddr {
        UserAddr::from_usize(0)
    }

    pub fn stval(&self) -> UserAddr {
        UserAddr::from_usize(0)
    }
}
