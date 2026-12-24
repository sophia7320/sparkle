use core::arch::global_asm;

use crate::mm::{PhysAddr, UserAddr};

/// Whether this target implements user-mode execution.
pub const USER_MODE_SUPPORTED: bool = false;

/// ELF `e_machine` value for loongarch64.
pub const ELF_MACHINE: u16 = 258;
/// `uname` machine name.
pub const ARCH_NAME: &str = "loongarch64";
/// Upper bound of the user virtual address range.
pub const USER_VA_LIMIT: usize = 1 << 48;
/// Top of the initial user stack.
pub const USER_STACK_TOP: UserAddr = UserAddr::from_usize(0x0000_0000_7fff_f000);
/// Number of pages mapped for the initial user stack.
pub const USER_STACK_PAGES: usize = 16;
/// Bytes below `USER_STACK_TOP` used for the initial stack pointer.
pub const USER_STACK_INITIAL_OFFSET: usize = 16;

global_asm!(
    r#"
    .section .text.entry, "ax"
    .globl _start
    _start:
        la.local $sp, __stack_top
        la.local $t0, __bss_start
        la.local $t1, __bss_end
    1:
        bgeu $t0, $t1, 2f
        st.d $zero, $t0, 0
        addi.d $t0, $t0, 8
        b 1b
    2:
        bl kernel_main
    3:
        idle 0
        b 3b
    "#,
    options(raw)
);

const UART0: *mut u8 = 0x1fe0_01e0 as *mut u8;

/// ACPI GED sleep-control register exposed by QEMU `virt`.
const GED_SLEEP_CTL: *mut u8 = 0x100e_001c as *mut u8;
/// SLP_TYP = 5 (S5) at bit 2, SLP_EN at bit 5.
const SLEEP_CTL_VALUE: u8 = (5 << 2) | 0x20;

pub fn console_write(s: &str) {
    console_write_bytes(s.as_bytes());
}

pub fn console_write_bytes(bytes: &[u8]) {
    // SAFETY: `UART0` is the identity-mapped UART MMIO register base.
    unsafe {
        for &byte in bytes {
            while (UART0.add(5).read_volatile() & 0x20) == 0 {}
            UART0.write_volatile(byte);
        }
    }
}

/// Power off the machine through the ACPI GED sleep-control register.
pub fn exit(_code: i32) -> ! {
    // SAFETY: `GED_SLEEP_CTL` is the identity-mapped ACPI GED sleep-control
    // MMIO register.
    unsafe {
        GED_SLEEP_CTL.write_volatile(SLEEP_CTL_VALUE);
    }
    halt()
}

pub fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

/// Full memory fence with compiler barrier semantics.
pub fn fence() {
    // SAFETY: `dbar 0` orders memory accesses and has no register operands.
    unsafe {
        core::arch::asm!("dbar 0", options(nostack));
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Virtio-mmio slots as `(base, length)` pairs (none known yet).
pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)] {
    &[]
}

/// Physical RAM range reserved for page allocation as `(start, end)`.
pub fn ram_range() -> (PhysAddr, PhysAddr) {
    (
        PhysAddr::from_usize(0x0100_0000),
        PhysAddr::from_usize(0x0200_0000),
    )
}

/// Kernel RAM range mapped identity (not implemented yet).
pub fn kernel_identity_range() -> (PhysAddr, PhysAddr) {
    (PhysAddr::from_usize(0), PhysAddr::from_usize(0))
}

/// MMIO range mapped identity (not implemented yet).
pub fn mmio_identity_range() -> (PhysAddr, PhysAddr) {
    (PhysAddr::from_usize(0), PhysAddr::from_usize(0))
}

/// PCI ECAM window as `(base, size)`.
pub fn pci_ecam() -> Option<(PhysAddr, usize)> {
    Some((PhysAddr::from_usize(0x2000_0000), 0x0800_0000))
}

/// PCI MMIO window as `(base, size)`.
pub fn pci_mmio_window() -> Option<(PhysAddr, usize)> {
    Some((PhysAddr::from_usize(0x4000_0000), 0x4000_0000))
}