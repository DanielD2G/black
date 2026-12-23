// Win64 import sites with identical low eleven return bits. Both calls
// use a six-byte IAT instruction, independently of the PE's load address.
.text
.macro wrapper label, api
    .globl \label
\label:
    subq $40, %rsp
    call *__imp_\api(%rip)
    addq $40, %rsp
    ret
.endm
wrapper mix_fill, memset
wrapper mix_floor, floorf
wrapper mix_cos, cosf
.org mix_fill + 2048, 0x90
wrapper mix_leave, LeaveCriticalSection
wrapper mix_enter, EnterCriticalSection
wrapper mix_wake, WakeConditionVariable

// Each frame first visits a different branchy checksum kernel. Exercise
// cold translations even after warmup, without writing executable pages.
.globl mix_checksum
mix_checksum:
    leaq .Lkernels(%rip), %rax
    movl %ecx, %ecx
    jmp *(%rax,%rcx,8)

.section .rdata,"dr"
.Lkernels:
.rept BLACK_FRAMES
    .quad 1f
    .text
1:  movl %edx, %eax
    .rept 16
        shrl %eax
        jnc 2f
        xorl $0xedb88320, %eax
2:
    .endr
    ret
    .section .rdata,"dr"
.endr
