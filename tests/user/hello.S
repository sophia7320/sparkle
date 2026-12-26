.section .text
.globl _start
_start:
#if defined(__loongarch__)
    ori $a7, $zero, 64
    ori $a0, $zero, 1
    la.local $a1, msg_start
    la.local $a2, msg_start_end
    sub.d $a2, $a2, $a1
    syscall 0

    ori $a7, $zero, 172
    syscall 0
    ori $t0, $zero, 2
    bne $a0, $t0, fail

    ori $a7, $zero, 64
    ori $a0, $zero, 1
    la.local $a1, msg_ok
    la.local $a2, msg_ok_end
    sub.d $a2, $a2, $a1
    syscall 0

    ori $a7, $zero, 93
    move $a0, $zero
    syscall 0

fail:
    ori $a7, $zero, 93
    ori $a0, $zero, 1
    syscall 0

1:
    b 1b
#else
    li a7, 64
    li a0, 1
    la a1, msg_start
    la a2, msg_start_end
    sub a2, a2, a1
    ecall

    li a7, 172
    ecall
    li t0, 2
    bne a0, t0, fail

    li a7, 64
    li a0, 1
    la a1, msg_ok
    la a2, msg_ok_end
    sub a2, a2, a1
    ecall

    li a7, 93
    li a0, 0
    ecall

fail:
    li a7, 93
    li a0, 1
    ecall

1:
    j 1b
#endif

.section .rodata
msg_start:
    .ascii "user start\n"
msg_start_end:
msg_ok:
    .ascii "user write: OK\n"
msg_ok_end:
