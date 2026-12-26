.section .text
.globl _start
_start:
#if defined(__loongarch__)
    move $fp, $zero
    bl init_main
    ori $a7, $zero, 93
    syscall 0
1:
    b 1b
#else
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    call init_main
    li a7, 93
    ecall
1:
    j 1b
#endif
