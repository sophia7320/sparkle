//! Trap-frame stub for targets without user-mode trap support.

use crate::mm::UserAddr;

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

    pub fn syscall_number(&self) -> usize {
        0
    }

    pub fn syscall_args(&self) -> [usize; 6] {
        [0; 6]
    }

    pub fn set_syscall_return(&mut self, _value: isize) {}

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
