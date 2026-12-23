.section .text
.globl _start
_start:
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

.section .rodata
msg_start:
    .ascii "user start\n"
msg_start_end:
msg_ok:
    .ascii "user write: OK\n"
msg_ok_end:
