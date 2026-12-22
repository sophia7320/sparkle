use core::arch::global_asm;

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

pub fn console_write(s: &str) {
    for &byte in s.as_bytes() {
        unsafe {
            while (UART0.add(5).read_volatile() & 0x20) == 0 {}
            UART0.write_volatile(byte);
        }
    }
}

/// Power off the machine through the SBI SRST extension (OpenSBI).
pub fn exit(code: i32) -> ! {
    let _ = code;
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

pub fn halt() -> ! {
    loop {
        unsafe {
            core::arch::asm!("wfi", options(nomem, nostack));
        }
    }
}
