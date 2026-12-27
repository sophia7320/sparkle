//! LoongArch64 hardware trap ABI and user-mode entry.

use core::arch::global_asm;

use crate::mm::{PhysAddr, UserAddr};

use super::flush_tlb;

const CSR_ESTAT_ECODE_SYSCALL: usize = 0x0b;
const ESTAT_TIMER_INTERRUPT: usize = 1 << 11;
const PRMD_PIE: usize = 1 << 2;
const REG_RA: usize = 1;
const REG_TP: usize = 2;
const REG_SP: usize = 3;
const REG_A0: usize = 4;
const REG_A1: usize = 5;
const REG_A2: usize = 6;
const REG_A3: usize = 7;
const REG_A4: usize = 8;
const REG_A5: usize = 9;
const REG_A7: usize = 11;

/// Register state saved by `__sparkle_user_trap_entry`.
///
/// The layout and field offsets are the ABI between the assembly trap entry
/// in `ostd` and the Rust trap policy in the kernel.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TrapFrame {
    regs: [usize; 32],
    era: usize,
    prmd: usize,
    estat: usize,
    badv: usize,
}

impl TrapFrame {
    /// True when this trap was caused by a user `syscall`.
    pub fn is_syscall(&self) -> bool {
        ((self.estat >> 16) & 0x3f) == CSR_ESTAT_ECODE_SYSCALL
    }

    pub fn is_write_page_fault(&self) -> bool {
        let ecode = (self.estat >> 16) & 0x3f;
        // PIS (store page invalid) or PME (page modification exception).
        ecode == 0x2 || ecode == 0x4
    }

    /// True when this trap was caused by a timer interrupt.
    pub fn is_timer_interrupt(&self) -> bool {
        self.cause() == 0 && self.estat & ESTAT_TIMER_INTERRUPT != 0
    }

    pub fn syscall_number(&self) -> usize {
        self.regs[REG_A7]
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

    /// Returns saved general-purpose register `index` (`r0`..`r31`).
    pub fn reg(&self, index: usize) -> Option<usize> {
        self.regs.get(index).copied()
    }

    /// Sets saved general-purpose register `index` (`r1`..`r31`); returns false
    /// out of range or for `r0`.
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

    /// Replaces the user program counter (`era`).
    pub fn set_sepc(&mut self, pc: UserAddr) {
        self.era = pc.as_usize();
    }

    /// Enables or disables interrupts after `ertn` returns to user mode.
    pub fn set_user_interrupts_enabled(&mut self, enabled: bool) {
        if enabled {
            self.prmd |= PRMD_PIE;
        } else {
            self.prmd &= !PRMD_PIE;
        }
    }

    pub fn advance_sepc(&mut self, bytes: usize) {
        self.era = self.era.wrapping_add(bytes);
    }

    pub fn rewind_sepc(&mut self, bytes: usize) {
        self.era = self.era.wrapping_sub(bytes);
    }

    pub fn set_tls(&mut self, tls: usize) {
        self.regs[REG_TP] = tls;
    }

    /// Creates the child trap frame for `fork`/`clone`.
    ///
    /// The parent's `era` is already advanced past the syscall. When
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
        self.era = entry.as_usize();
        // PRMD.PPLV = 3 (user mode), PIE = 1 (interrupts enabled).
        self.prmd = 0b111;
        self.estat = 0;
        self.badv = 0;
    }

    pub fn cause(&self) -> usize {
        (self.estat >> 16) & 0x3f
    }

    pub fn sepc(&self) -> UserAddr {
        UserAddr::from_usize(self.era)
    }

    pub fn stval(&self) -> UserAddr {
        UserAddr::from_usize(self.badv)
    }
}

global_asm!(
    r#"
    .section .text
    .balign 4096
    .globl __sparkle_user_tlb_refill
    .type __sparkle_user_tlb_refill, @function
__sparkle_user_tlb_refill:
    csrwr $t0, 0x8b
    csrrd $t0, 0x1b
    lddir $t0, $t0, 3
    beqz $t0, .Lloongarch_tlb_invalid
    lddir $t0, $t0, 2
    beqz $t0, .Lloongarch_tlb_invalid
    lddir $t0, $t0, 1
    beqz $t0, .Lloongarch_tlb_invalid
    ldpte $t0, 0
    ldpte $t0, 1
    b .Lloongarch_tlb_fill
.Lloongarch_tlb_invalid:
    csrwr $zero, 0x8c
    csrwr $zero, 0x8d
.Lloongarch_tlb_fill:
    tlbfill
    csrrd $t0, 0x8b
    ertn
    .size __sparkle_user_tlb_refill, . - __sparkle_user_tlb_refill

    .balign 4096
    .globl __sparkle_user_trap_entry
    .type __sparkle_user_trap_entry, @function
__sparkle_user_trap_entry:
    csrwr $t0, 0x31
    csrwr $t1, 0x32
    csrwr $sp, 0x33
    csrrd $sp, 0x30
    addi.d $sp, $sp, -288
    st.d $zero, $sp, 0
    st.d $ra, $sp, 8
    st.d $tp, $sp, 16
    csrrd $t0, 0x33
    st.d $t0, $sp, 24
    st.d $a0, $sp, 32
    st.d $a1, $sp, 40
    st.d $a2, $sp, 48
    st.d $a3, $sp, 56
    st.d $a4, $sp, 64
    st.d $a5, $sp, 72
    st.d $a6, $sp, 80
    st.d $a7, $sp, 88
    st.d $t2, $sp, 112
    st.d $t3, $sp, 120
    st.d $t4, $sp, 128
    st.d $t5, $sp, 136
    st.d $t6, $sp, 144
    st.d $t7, $sp, 152
    st.d $t8, $sp, 160
    st.d $r21, $sp, 168
    st.d $fp, $sp, 176
    st.d $s0, $sp, 184
    st.d $s1, $sp, 192
    st.d $s2, $sp, 200
    st.d $s3, $sp, 208
    st.d $s4, $sp, 216
    st.d $s5, $sp, 224
    st.d $s6, $sp, 232
    st.d $s7, $sp, 240
    st.d $s8, $sp, 248
    csrrd $t0, 0x31
    st.d $t0, $sp, 96
    csrrd $t0, 0x32
    st.d $t0, $sp, 104
    csrrd $t0, 0x6
    st.d $t0, $sp, 256
    csrrd $t0, 0x1
    st.d $t0, $sp, 264
    csrrd $t0, 0x5
    st.d $t0, $sp, 272
    csrrd $t0, 0x7
    st.d $t0, $sp, 280
    move $a0, $sp
    bl __sparkle_trap_rust

    ld.d $t0, $sp, 264
    csrwr $t0, 0x1
    ld.d $t0, $sp, 256
    csrwr $t0, 0x6
    ld.d $t0, $sp, 24
    csrwr $t0, 0x33
    ld.d $ra, $sp, 8
    ld.d $tp, $sp, 16
    ld.d $a0, $sp, 32
    ld.d $a1, $sp, 40
    ld.d $a2, $sp, 48
    ld.d $a3, $sp, 56
    ld.d $a4, $sp, 64
    ld.d $a5, $sp, 72
    ld.d $a6, $sp, 80
    ld.d $a7, $sp, 88
    ld.d $t0, $sp, 96
    ld.d $t1, $sp, 104
    ld.d $t2, $sp, 112
    ld.d $t3, $sp, 120
    ld.d $t4, $sp, 128
    ld.d $t5, $sp, 136
    ld.d $t6, $sp, 144
    ld.d $t7, $sp, 152
    ld.d $t8, $sp, 160
    ld.d $r21, $sp, 168
    ld.d $fp, $sp, 176
    ld.d $s0, $sp, 184
    ld.d $s1, $sp, 192
    ld.d $s2, $sp, 200
    ld.d $s3, $sp, 208
    ld.d $s4, $sp, 216
    ld.d $s5, $sp, 224
    ld.d $s6, $sp, 232
    ld.d $s7, $sp, 240
    ld.d $s8, $sp, 248
    csrrd $sp, 0x33
    ertn
    .size __sparkle_user_trap_entry, . - __sparkle_user_trap_entry

    .balign 4
    .globl __sparkle_enter_user_root
    .type __sparkle_enter_user_root, @function
__sparkle_enter_user_root:
    move $t0, $a0
    csrwr $a0, 0x19
    csrwr $t0, 0x1a
    la.local $t0, __sparkle_trap_stack_top
    csrwr $t0, 0x30
    invtlb 0x0, $zero, $zero
    dbar 0
    ibar 0
    csrwr $a1, 0x6
    li.d $t0, 7
    csrwr $t0, 0x1
    move $sp, $a2
    move $ra, $zero
    move $tp, $zero
    move $a0, $zero
    move $a1, $zero
    move $a2, $zero
    move $a3, $zero
    move $a4, $zero
    move $a5, $zero
    move $a6, $zero
    move $a7, $zero
    move $t0, $zero
    move $t1, $zero
    move $t2, $zero
    move $t3, $zero
    move $t4, $zero
    move $t5, $zero
    move $t6, $zero
    move $t7, $zero
    move $t8, $zero
    move $r21, $zero
    move $fp, $zero
    move $s0, $zero
    move $s1, $zero
    move $s2, $zero
    move $s3, $zero
    move $s4, $zero
    move $s5, $zero
    move $s6, $zero
    move $s7, $zero
    move $s8, $zero
    ertn
    .size __sparkle_enter_user_root, . - __sparkle_enter_user_root

    .section .bss.trap_stack, "aw", @nobits
    .balign 4096
    .globl __sparkle_trap_stack
__sparkle_trap_stack:
    .space 32768
    .globl __sparkle_trap_stack_top
__sparkle_trap_stack_top:
    "#,
    options(raw)
);

unsafe extern "C" {
    fn __sparkle_enter_user_root(root_phys_addr: usize, entry: usize, stack_top: usize) -> !;
}

/// Switches the active page table root without entering user mode.
pub fn switch_root(root_phys_addr: PhysAddr) {
    let root = root_phys_addr.as_usize();
    let low = root;
    let high = root;
    // SAFETY: `PGDL`/`PGDH` are supervisor CSRs and the root is a live
    // page-table page. The following flush invalidates all old translations.
    unsafe {
        core::arch::asm!(
            "csrwr {low}, 0x19",
            "csrwr {high}, 0x1a",
            low = inout(reg) low => _,
            high = inout(reg) high => _,
            options(nostack)
        );
    }
    flush_tlb();
}

/// Switches to user mode using the root page-table physical address.
pub fn enter_user_root(root_phys_addr: PhysAddr, entry: UserAddr, stack_top: UserAddr) -> ! {
    // SAFETY: the caller supplied a live root and user entry/stack addresses;
    // the assembly installs root and trap stack, flushes, and executes `ertn`.
    unsafe {
        __sparkle_enter_user_root(
            root_phys_addr.as_usize(),
            entry.as_usize(),
            stack_top.as_usize(),
        )
    }
}
