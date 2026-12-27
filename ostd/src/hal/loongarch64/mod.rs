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
/// Syscall argument index carrying TLS for `clone`.
pub const CLONE_TLS_ARG: usize = 4;
/// Syscall argument index carrying child TID for `clone`.
pub const CLONE_CHILD_TID_ARG: usize = 3;

/// ELF `e_machine` value for loongarch64.
pub const ELF_MACHINE: u16 = 258;
/// `uname` machine name.
pub const ARCH_NAME: &str = "loongarch64";
/// Upper bound of the user virtual address range (48-bit VA lower half).
pub const USER_VA_LIMIT: usize = 1 << 47;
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
        la.local $sp, __stack_top
        la.local $t0, __bss_start
        la.local $t1, __bss_end
    1:
        bgeu $t0, $t1, 2f
        st.d $zero, $t0, 0
        addi.d $t0, $t0, 8
        b 1b
    2:
        // DMW0 maps the low PLV0 physical-identity range for kernel code,
        // stacks, page tables, RAM and MMIO; user PLV3 accesses use PGDL.
        li.d $t0, 0x11
        csrwr $t0, 0x180
        // STLBPS.PS = 12 (4 KiB base page).
        li.d $t0, 12
        csrwr $t0, 0x1e
        // PWCL/PWCH configure four 9-bit page-table levels.
        li.d $t0, 0x13e4d52c
        csrwr $t0, 0x1c
        li.d $t0, 0x267
        csrwr $t0, 0x1d
        la.local $t0, __sparkle_user_tlb_refill
        csrwr $t0, 0x88
        la.local $t0, __sparkle_user_trap_entry
        csrwr $t0, 0xc
        la.local $t0, __sparkle_trap_stack_top
        csrwr $t0, 0x30
        // ECFG.VS = 0, interrupts disabled; PRMD starts at PLV0.
        move $t0, $zero
        csrwr $t0, 0x4
        csrwr $t0, 0x1
        // EUEN.FPE: allow user base floating-point instructions.
        li.d $t0, 1
        csrwr $t0, 0x2
        // CRMD: PLV0, PG=1, DA=0, DATF/DATM coherent cached, IE=0.
        li.d $t0, 0xb0
        csrwr $t0, 0x0
        invtlb 0x0, $zero, $zero
        dbar 0
        ibar 0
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

const ECFG_TIMER: usize = 1 << 11;
const TCFG_EN: usize = 1 << 0;
/// Timer count field (bits 2..47), also the largest programmable one-shot value.
const TCFG_VAL_MASK: usize = 0x0000_ffff_ffff_fffc;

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

fn read_time() -> u64 {
    let ticks: usize;
    let high: usize;
    // SAFETY: `rdtime.d` reads the constant counter without touching memory.
    unsafe {
        core::arch::asm!(
            "rdtime.d {}, {}",
            out(reg) ticks,
            out(reg) high,
            options(nomem, nostack)
        );
    }
    let _ = high;
    ticks as u64
}

fn read_cpucfg(index: usize) -> usize {
    let bits: usize;
    // SAFETY: `cpucfg` reads an architectural configuration word without
    // dereferencing memory.
    unsafe {
        core::arch::asm!(
            "cpucfg {}, {}",
            out(reg) bits,
            in(reg) index,
            options(nomem, nostack)
        );
    }
    bits
}

fn timer_frequency_hz() -> u64 {
    static CACHED_FREQ_HZ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    let cached = CACHED_FREQ_HZ.load(core::sync::atomic::Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let base_freq = read_cpucfg(4) & 0xffff_ffff;
    let mul_div = read_cpucfg(5);
    let mul = mul_div & 0xffff;
    let div = (mul_div >> 16) & 0xffff;
    let freq = if mul == 0 || div == 0 {
        100_000_000
    } else {
        ((base_freq * mul / div) as u64).max(1)
    };
    CACHED_FREQ_HZ.store(freq, core::sync::atomic::Ordering::Relaxed);
    freq
}

/// Monotonic time in microseconds since an arbitrary kernel epoch.
pub fn current_time_us() -> u64 {
    let ticks = read_time();
    let freq = timer_frequency_hz();
    let seconds = ticks / freq;
    let remainder = ticks % freq;
    seconds
        .saturating_mul(1_000_000)
        .saturating_add(remainder.saturating_mul(1_000_000) / freq)
}

/// Monotonic time in milliseconds since an arbitrary kernel epoch.
pub fn current_time_ms() -> u64 {
    current_time_us() / 1_000
}

/// Busy-waits for `ms` milliseconds using the architecture time counter.
pub fn busy_wait_ms(ms: u64) {
    let freq = timer_frequency_hz();
    let ticks_per_ms = (freq / 1_000).max(1);
    let deadline = read_time().saturating_add(ms.saturating_mul(ticks_per_ms));
    while read_time() < deadline {
        core::hint::spin_loop();
    }
}

/// Enables timer interrupts on the local hart.
pub fn enable_timer_interrupt() {
    let mut ecfg: usize;
    // SAFETY: `ECFG` is a supervisor CSR and `ECFG.IM.TIMER` gates the timer
    // interrupt source without touching memory.
    unsafe {
        core::arch::asm!(
            "csrrd {ecfg}, 0x4",
            ecfg = out(reg) ecfg,
            options(nomem, nostack)
        );
    }
    ecfg |= ECFG_TIMER;
    // SAFETY: `ECFG` is a supervisor CSR; writing back the enabled timer bit
    // does not access memory.
    unsafe {
        core::arch::asm!(
            "csrwr {ecfg}, 0x4",
            ecfg = in(reg) ecfg,
            options(nostack)
        );
    }
}

/// Acknowledges a pending timer interrupt by disarming the timer and clearing
/// the pending timer status bit.
///
/// The caller must call [`set_next_timer_after_us`] to arm the next deadline.
pub fn acknowledge_timer_interrupt() {
    let zero = 0usize;
    let one = 1usize;
    // SAFETY: `TCFG` and `TICLR` are supervisor CSRs. Writing zero disables
    // the one-shot timer and writing one clears the timer interrupt status.
    unsafe {
        core::arch::asm!(
            "csrwr {zero}, 0x41",
            "csrwr {one}, 0x44",
            zero = in(reg) zero,
            one = in(reg) one,
            options(nostack)
        );
    }
}

/// Programs the one-shot timer to fire after `delta_us` microseconds.
pub fn set_next_timer_after_us(delta_us: u64) {
    let freq = timer_frequency_hz() as u128;
    let ticks = ((delta_us as u128 * freq) / 1_000_000).min(TCFG_VAL_MASK as u128) as u64;
    // TCFG cannot encode the low two count bits; round down and keep nonzero.
    let ticks = (ticks & !0x3).max(4);
    let config = ticks as usize | TCFG_EN;
    // SAFETY: `TCFG` is a supervisor CSR; `config` programs a relative
    // one-shot deadline without accessing memory.
    unsafe {
        core::arch::asm!(
            "csrwr {config}, 0x41",
            config = in(reg) config,
            options(nostack)
        );
    }
}

/// Flushes all local TLB entries.
pub fn flush_tlb() {
    // SAFETY: `invtlb 0x0` invalidates local TLB translations and has no
    // memory operands.
    unsafe {
        core::arch::asm!("dbar 0", "invtlb 0x0, $r0, $r0", "dbar 0", options(nostack));
    }
}

/// Virtio-mmio slots as `(base, length)` pairs (none known yet).
pub fn virtio_mmio_slots() -> &'static [(PhysAddr, usize)] {
    &[]
}

/// Physical RAM range reserved for page allocation as `(start, end)`.
pub fn ram_range() -> (PhysAddr, PhysAddr) {
    // Low RAM ends at 0x1000_0000; the following addresses are MMIO.
    let end = core::cmp::min(0x0400_0000 + super::FRAME_POOL_BYTES, 0x1000_0000);
    (PhysAddr::from_usize(0x0400_0000), PhysAddr::from_usize(end))
}

/// Kernel physical identity range covered by the boot direct map.
pub fn kernel_identity_range() -> (PhysAddr, PhysAddr) {
    let pool_end = core::cmp::min(0x0400_0000 + super::FRAME_POOL_BYTES, 0x1000_0000);
    (
        PhysAddr::from_usize(0x0020_0000),
        PhysAddr::from_usize(core::cmp::max(0x0600_0000, pool_end)),
    )
}

/// MMIO physical identity range covered by the boot direct map.
pub fn mmio_identity_range() -> (PhysAddr, PhysAddr) {
    (
        PhysAddr::from_usize(0x1000_0000),
        PhysAddr::from_usize(0x8000_0000),
    )
}

/// PCI ECAM window as `(base, size)`.
pub fn pci_ecam() -> Option<(PhysAddr, usize)> {
    Some((PhysAddr::from_usize(0x2000_0000), 0x0800_0000))
}

/// PCI MMIO window as `(base, size)`.
pub fn pci_mmio_window() -> Option<(PhysAddr, usize)> {
    Some((PhysAddr::from_usize(0x4000_0000), 0x4000_0000))
}
