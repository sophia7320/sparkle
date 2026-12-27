use core::arch::global_asm;

use crate::mm::{PhysAddr, UserAddr};

pub(crate) mod paging;
pub(crate) mod trap;

pub use trap::TrapFrame;
pub(crate) use trap::{enter_user_root, switch_root};
pub(crate) mod signal;
pub use signal::{
    RT_SIGFRAME_SIZE, RT_SIGFRAME_UC_OFFSET, SIGRETURN_TRAMPOLINE_BYTES, SIGRETURN_TRAMPOLINE_VA,
    decode_rt_sigframe, encode_rt_sigframe,
};

/// Whether this target implements user-mode execution.
pub const USER_MODE_SUPPORTED: bool = true;
/// Syscall argument index carrying TLS for `clone` (RISC-V ABI order).
pub const CLONE_TLS_ARG: usize = 3;
/// Syscall argument index carrying child TID for `clone` (RISC-V ABI order).
pub const CLONE_CHILD_TID_ARG: usize = 4;

/// ELF `e_machine` value for riscv64.
pub const ELF_MACHINE: u16 = 243;
/// `uname` machine name.
pub const ARCH_NAME: &str = "riscv64";
/// Upper bound of the user virtual address range (Sv39).
pub const USER_VA_LIMIT: usize = 1 << 39;
/// Top of the initial user stack.
pub const USER_STACK_TOP: UserAddr = UserAddr::from_usize(0x0000_0000_7fff_f000);
/// Number of pages mapped for the initial user stack.
pub const USER_STACK_PAGES: usize = 256;
/// Bytes below `USER_STACK_TOP` used for the initial stack pointer.
pub const USER_STACK_INITIAL_OFFSET: usize = 16;

global_asm!(
    r#"
    .section .text.entry, "ax"
    .globl _start
    _start:
        .option push
        .option norelax
        la sp, __stack_top
        la t0, __bss_start
        la t1, __bss_end
        .option pop
    1:
        bgeu t0, t1, 2f
        sd zero, 0(t0)
        addi t0, t0, 8
        j 1b
    2:
        call kernel_main
    3:
        wfi
        j 3b
    "#,
    options(raw)
);

const UART0: *mut u8 = 0x1000_0000 as *mut u8;

/// Virtio-mmio slots exposed by QEMU `virt`.
const VIRTIO_MMIO_SLOTS: [(PhysAddr, usize); 8] = [
    (PhysAddr::from_usize(0x1000_1000), 0x1000),
    (PhysAddr::from_usize(0x1000_2000), 0x1000),
    (PhysAddr::from_usize(0x1000_3000), 0x1000),
    (PhysAddr::from_usize(0x1000_4000), 0x1000),
    (PhysAddr::from_usize(0x1000_5000), 0x1000),
    (PhysAddr::from_usize(0x1000_6000), 0x1000),
    (PhysAddr::from_usize(0x1000_7000), 0x1000),
    (PhysAddr::from_usize(0x1000_8000), 0x1000),
];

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

/// Power off the machine through the SBI SRST extension (OpenSBI).
pub fn exit(_code: i32) -> ! {
    // SAFETY: `ecall` issues the SBI SRST shutdown request with the documented
    // register ABI, and the return registers are captured as outputs.
    unsafe {
        core::arch::asm!(
            "ecall",
            in("a7") 0x5352_5354usize, // "SRST"
            in("a6") 0usize,
            inlateout("a0") 0usize => _,
            inlateout("a1") 0usize => _,
            options(nostack)
        );
    }
    halt()
}

const TIMEBASE_HZ: u64 = 10_000_000;
const BOOT_TIME_OFFSET_US: u64 = 1_000_000;
const SIE_STIE: usize = 1 << 5;
const SBI_EXT_TIME: usize = 0x5449_4D45;
const SBI_TIME_SET_TIMER: usize = 0;

fn read_time() -> u64 {
    let ticks: u64;
    // SAFETY: `rdtime` reads the time CSR into `ticks` without touching memory.
    unsafe {
        core::arch::asm!("rdtime {ticks}", ticks = out(reg) ticks, options(nomem, nostack));
    }
    ticks
}

/// Monotonic time in microseconds since an arbitrary kernel epoch.
pub fn current_time_us() -> u64 {
    BOOT_TIME_OFFSET_US + read_time() / (TIMEBASE_HZ / 1_000_000)
}

/// Monotonic time in milliseconds since an arbitrary kernel epoch.
pub fn current_time_ms() -> u64 {
    current_time_us() / 1_000
}

/// Busy-waits for `ms` milliseconds using the architecture time counter.
pub fn busy_wait_ms(ms: u64) {
    let ticks_per_ms = TIMEBASE_HZ / 1_000;
    let deadline = read_time().saturating_add(ms.saturating_mul(ticks_per_ms));
    while read_time() < deadline {
        core::hint::spin_loop();
    }
}

fn sbi_set_timer(ticks: u64) {
    // SAFETY: `ecall` issues the SBI TIME extension call with the documented
    // register ABI; `a0`/`a1` are return registers and `ticks` occupies `a0`.
    unsafe {
        core::arch::asm!(
            "ecall",
            in("a7") SBI_EXT_TIME,
            in("a6") SBI_TIME_SET_TIMER,
            inlateout("a0") ticks as usize => _,
            lateout("a1") _,
            options(nostack)
        );
    }
}

/// Enables supervisor timer interrupts on the local hart.
pub fn enable_timer_interrupt() {
    // SAFETY: setting `sie.STIE` enables the supervisor timer interrupt source.
    unsafe {
        core::arch::asm!("csrs sie, {bits}", bits = in(reg) SIE_STIE, options(nostack));
    }
}

/// Acknowledges a supervisor timer interrupt by disarming the timer.
///
/// The caller must call [`set_next_timer_after_us`] to arm the next deadline.
pub fn acknowledge_timer_interrupt() {
    sbi_set_timer(u64::MAX);
}

/// Programs the supervisor timer to fire after `delta_us` microseconds.
pub fn set_next_timer_after_us(delta_us: u64) {
    let ticks = delta_us.saturating_mul(TIMEBASE_HZ) / 1_000_000;
    sbi_set_timer(read_time().saturating_add(ticks.max(1)));
}

/// Flushes non-global TLB entries for the local hart.
pub fn flush_tlb() {
    // SAFETY: `sfence.vma` is valid in supervisor mode and has no memory operands.
    unsafe {
        core::arch::asm!("sfence.vma", options(nostack));
    }
}

pub fn halt() -> ! {
    loop {
        // SAFETY: `wfi` waits for an interrupt and has no memory or stack effects.
        unsafe {
            core::arch::asm!("wfi", options(nomem, nostack));
        }
    }
}

/// Full memory fence with compiler barrier semantics.
pub fn fence() {
    // SAFETY: `fence` orders memory accesses and has no register operands.
    unsafe {
        core::arch::asm!("fence", options(nostack));
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Virtio-mmio slots as `(base, length)` pairs.
pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)] {
    &VIRTIO_MMIO_SLOTS
}

/// Physical RAM range reserved for page allocation as `(start, end)`.
pub fn ram_range() -> (PhysAddr, PhysAddr) {
    (
        PhysAddr::from_usize(0x8400_0000),
        PhysAddr::from_usize(0x8400_0000 + super::FRAME_POOL_BYTES),
    )
}

/// Kernel RAM range mapped identity with 2 MiB pages.
///
/// Covers the kernel image and the entire configured frame pool, including when
/// `SPARKLE_FRAME_POOL_MB` grows beyond the default 128 MiB pool.
pub fn kernel_identity_range() -> (PhysAddr, PhysAddr) {
    let pool_end = 0x8400_0000 + super::FRAME_POOL_BYTES;
    let end = pool_end.max(0x9000_0000);
    let end = end.div_ceil(2 * 1024 * 1024) * 2 * 1024 * 1024;
    (PhysAddr::from_usize(0x8000_0000), PhysAddr::from_usize(end))
}

/// MMIO range mapped identity with 4 KiB pages.
pub fn mmio_identity_range() -> (PhysAddr, PhysAddr) {
    (
        PhysAddr::from_usize(0x1000_0000),
        PhysAddr::from_usize(0x1001_0000),
    )
}

/// PCI ECAM window as `(base, size)`, if available.
pub fn pci_ecam() -> Option<(PhysAddr, usize)> {
    None
}

/// PCI MMIO window as `(base, size)`, if available.
pub fn pci_mmio_window() -> Option<(PhysAddr, usize)> {
    None
}
