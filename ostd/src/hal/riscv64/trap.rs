//! riscv64 hardware trap ABI and user-mode entry.

use core::arch::global_asm;

use super::paging::SATP_MODE_SV39;
use crate::mm::{PhysAddr, UserAddr};

global_asm!(
    r#"
    .section .text
    .align 4
    .globl __sparkle_user_trap_entry
__sparkle_user_trap_entry:
    csrrw sp, sscratch, sp
    addi sp, sp, -288
    sd x0, 0(sp)
    sd x1, 8(sp)
    sd x3, 24(sp)
    sd x4, 32(sp)
    sd x5, 40(sp)
    sd x6, 48(sp)
    sd x7, 56(sp)
    sd x8, 64(sp)
    sd x9, 72(sp)
    sd x10, 80(sp)
    sd x11, 88(sp)
    sd x12, 96(sp)
    sd x13, 104(sp)
    sd x14, 112(sp)
    sd x15, 120(sp)
    sd x16, 128(sp)
    sd x17, 136(sp)
    sd x18, 144(sp)
    sd x19, 152(sp)
    sd x20, 160(sp)
    sd x21, 168(sp)
    sd x22, 176(sp)
    sd x23, 184(sp)
    sd x24, 192(sp)
    sd x25, 200(sp)
    sd x26, 208(sp)
    sd x27, 216(sp)
    sd x28, 224(sp)
    sd x29, 232(sp)
    sd x30, 240(sp)
    sd x31, 248(sp)
    csrr t0, sscratch
    sd t0, 16(sp)
    csrr t0, sepc
    sd t0, 256(sp)
    csrr t0, sstatus
    sd t0, 264(sp)
    csrr t0, scause
    sd t0, 272(sp)
    csrr t0, stval
    sd t0, 280(sp)
    mv a0, sp
    call __sparkle_trap_rust
    ld t0, 256(sp)
    csrw sepc, t0
    ld t0, 264(sp)
    csrw sstatus, t0
    la t0, __sparkle_trap_stack_top
    csrw sscratch, t0
    ld x1, 8(sp)
    ld x3, 24(sp)
    ld x4, 32(sp)
    ld x5, 40(sp)
    ld x6, 48(sp)
    ld x7, 56(sp)
    ld x8, 64(sp)
    ld x9, 72(sp)
    ld x10, 80(sp)
    ld x11, 88(sp)
    ld x12, 96(sp)
    ld x13, 104(sp)
    ld x14, 112(sp)
    ld x15, 120(sp)
    ld x16, 128(sp)
    ld x17, 136(sp)
    ld x18, 144(sp)
    ld x19, 152(sp)
    ld x20, 160(sp)
    ld x21, 168(sp)
    ld x22, 176(sp)
    ld x23, 184(sp)
    ld x24, 192(sp)
    ld x25, 200(sp)
    ld x26, 208(sp)
    ld x27, 216(sp)
    ld x28, 224(sp)
    ld x29, 232(sp)
    ld x30, 240(sp)
    ld x31, 248(sp)
    ld sp, 16(sp)
    sret

    .section .bss.trap_stack, "aw", @nobits
    .align 12
    .globl __sparkle_trap_stack
__sparkle_trap_stack:
    .space 32768
    .globl __sparkle_trap_stack_top
__sparkle_trap_stack_top:
    "#,
    options(raw)
);

const SCAUSE_ECALL_FROM_U: usize = 8;
const SCAUSE_INTERRUPT: usize = 1 << 63;
const SCAUSE_SUPERVISOR_TIMER: usize = 5;
const SSTATUS_SIE: usize = 1 << 1;
const SSTATUS_SPIE: usize = 1 << 5;
const SSTATUS_SPP: usize = 1 << 8;
const SSTATUS_SUM: usize = 1 << 18;
/// `sstatus` bits cleared before entering U-mode: SIE, SPP, and SUM.
const SSTATUS_USER_CLEAR: usize = SSTATUS_SIE | SSTATUS_SPP | SSTATUS_SUM;
const REG_RA: usize = 1;
const REG_SP: usize = 2;
const REG_TP: usize = 4;
const REG_A0: usize = 10;
const REG_A1: usize = 11;
const REG_A2: usize = 12;
const REG_A3: usize = 13;
const REG_A4: usize = 14;
const REG_A5: usize = 15;
const REG_SYSCALL_NUM: usize = 17;

/// Register state saved by `__sparkle_user_trap_entry`.
///
/// The layout and field offsets are the ABI between the assembly trap entry
/// in `ostd` and the Rust trap policy in the kernel.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrapFrame {
    regs: [usize; 32],
    sepc: usize,
    sstatus: usize,
    scause: usize,
    stval: usize,
}

impl TrapFrame {
    /// True when this trap was caused by a user `ecall` (syscall).
    pub fn is_syscall(&self) -> bool {
        self.scause == SCAUSE_ECALL_FROM_U
    }

    pub fn is_write_page_fault(&self) -> bool {
        self.scause == 15
    }

    /// True when this trap was caused by a supervisor timer interrupt.
    pub fn is_timer_interrupt(&self) -> bool {
        self.scause & SCAUSE_INTERRUPT != 0
            && self.scause & !SCAUSE_INTERRUPT == SCAUSE_SUPERVISOR_TIMER
    }

    pub fn syscall_number(&self) -> usize {
        self.regs[REG_SYSCALL_NUM]
    }

    pub fn syscall_args(&self) -> [usize; 6] {
        [
            self.regs[REG_A0],
            self.regs[REG_A1],
            self.regs[REG_A2],
            self.regs[REG_A3],
            self.regs[REG_A4],
            self.regs[REG_A5],
        ]
    }

    pub fn set_syscall_return(&mut self, value: isize) {
        self.regs[REG_A0] = value as usize;
    }

    /// Returns syscall argument `index` (`a0`..`a5`), or `None` out of range.
    pub fn syscall_arg(&self, index: usize) -> Option<usize> {
        self.syscall_args().get(index).copied()
    }

    /// Sets syscall argument `index` (`a0`..`a5`); returns false out of range.
    pub fn set_syscall_arg(&mut self, index: usize, value: usize) -> bool {
        if index >= 6 {
            return false;
        }
        self.regs[REG_A0 + index] = value;
        true
    }

    /// Returns saved general-purpose register `index` (`x0`..`x31`).
    pub fn reg(&self, index: usize) -> Option<usize> {
        self.regs.get(index).copied()
    }

    /// Sets saved general-purpose register `index` (`x1`..`x31`); returns false
    /// out of range or for `x0`.
    pub fn set_reg(&mut self, index: usize, value: usize) -> bool {
        if index == 0 {
            return false;
        }
        let Some(slot) = self.regs.get_mut(index) else {
            return false;
        };
        *slot = value;
        true
    }

    /// Returns the saved user stack pointer (`sp`).
    pub fn sp(&self) -> UserAddr {
        UserAddr::from_usize(self.regs[REG_SP])
    }

    /// Sets the saved user stack pointer (`sp`).
    pub fn set_sp(&mut self, sp: UserAddr) {
        self.regs[REG_SP] = sp.as_usize();
    }

    /// Returns the saved user return address (`ra`).
    pub fn ra(&self) -> UserAddr {
        UserAddr::from_usize(self.regs[REG_RA])
    }

    /// Sets the saved user return address (`ra`).
    pub fn set_ra(&mut self, ra: UserAddr) {
        self.regs[REG_RA] = ra.as_usize();
    }

    /// Replaces the user program counter (`sepc`).
    pub fn set_sepc(&mut self, pc: UserAddr) {
        self.sepc = pc.as_usize();
    }

    /// Enables or disables interrupts after `sret` returns to user mode.
    pub fn set_user_interrupts_enabled(&mut self, enabled: bool) {
        if enabled {
            self.sstatus |= SSTATUS_SPIE;
        } else {
            self.sstatus &= !SSTATUS_SPIE;
        }
    }

    pub fn advance_sepc(&mut self, bytes: usize) {
        self.sepc = self.sepc.wrapping_add(bytes);
    }

    pub fn rewind_sepc(&mut self, bytes: usize) {
        self.sepc = self.sepc.wrapping_sub(bytes);
    }

    pub fn set_tls(&mut self, tls: usize) {
        self.regs[REG_TP] = tls;
    }

    /// Creates the child trap frame for `fork`/`clone`.
    ///
    /// The parent's `sepc` is already advanced past the syscall. When
    /// `new_sp` is provided, it becomes the child's initial stack pointer.
    pub fn fork_child(&self, new_sp: Option<UserAddr>) -> Self {
        let mut child = *self;
        child.regs[REG_A0] = 0;
        if let Some(sp) = new_sp {
            child.regs[REG_SP] = sp.as_usize();
        }
        child
    }

    /// Replaces user register state for a fresh program image (`execve`).
    pub fn reset_user(&mut self, entry: UserAddr, stack_pointer: UserAddr) {
        self.regs = [0; 32];
        self.regs[REG_SP] = stack_pointer.as_usize();
        self.sepc = entry.as_usize();
        self.scause = 0;
        self.stval = 0;
        let user_bits = SSTATUS_SIE | SSTATUS_SPIE | SSTATUS_SPP | SSTATUS_SUM;
        self.sstatus = (self.sstatus & !user_bits) | SSTATUS_SPIE;
    }

    pub fn cause(&self) -> usize {
        self.scause
    }

    pub fn sepc(&self) -> UserAddr {
        UserAddr::from_usize(self.sepc)
    }

    pub fn stval(&self) -> UserAddr {
        UserAddr::from_usize(self.stval)
    }
}

unsafe extern "C" {
    fn __sparkle_user_trap_entry();
    static __sparkle_trap_stack_top: u8;
}

/// Switches the active page table root without entering user mode.
pub fn switch_root(root_phys_addr: PhysAddr) {
    let satp = (SATP_MODE_SV39 << 60) | (root_phys_addr.as_usize() >> 12);
    // SAFETY: `satp` is a supervisor CSR; writing a valid Sv39 root and
    // executing `sfence.vma` is permitted in supervisor mode.
    unsafe {
        core::arch::asm!(
            "csrw satp, {satp}",
            "sfence.vma",
            satp = in(reg) satp,
            options(nostack)
        );
    }
}

/// Switches to U-mode using the root page-table physical address.
pub fn enter_user_root(root_phys_addr: PhysAddr, entry: UserAddr, stack_top: UserAddr) -> ! {
    let satp = (SATP_MODE_SV39 << 60) | (root_phys_addr.as_usize() >> 12);
    let trap_entry = __sparkle_user_trap_entry as *const () as usize;
    let trap_top = core::ptr::addr_of!(__sparkle_trap_stack_top) as usize;
    let mut sstatus: usize;
    // SAFETY: reading the `sstatus` CSR is permitted in supervisor mode.
    unsafe {
        core::arch::asm!("csrr {sstatus}, sstatus", sstatus = out(reg) sstatus);
    }
    let new_sstatus = (sstatus & !SSTATUS_USER_CLEAR) | SSTATUS_SPIE;
    // SAFETY: the trap entry symbol and trap stack top are linked into this
    // crate; `sret` transfers control to the prepared user entry point.
    unsafe {
        core::arch::asm!(
            "csrw stvec, {trap_entry}",
            "csrw satp, {satp}",
            "sfence.vma",
            "csrw sscratch, {trap_top}",
            "csrw sepc, {entry}",
            "csrw sstatus, {status}",
            "mv sp, {stack}",
            "sret",
            trap_entry = in(reg) trap_entry,
            satp = in(reg) satp,
            trap_top = in(reg) trap_top,
            entry = in(reg) entry.as_usize(),
            status = in(reg) new_sstatus,
            stack = in(reg) stack_top.as_usize(),
            options(noreturn)
        );
    }
}
