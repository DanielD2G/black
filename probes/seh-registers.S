// Use distinct patterns in both halves of every nonvolatile XMM register.
.macro save_all offset
.irp n,6,7,8,9,10,11,12,13,14,15
    movdqa %xmm\n, \offset + 16*(\n-6)(%rsp)
    .seh_savexmm %xmm\n, \offset + 16*(\n-6)
.endr
.endm
.macro clear_all
.irp n,6,7,8,9,10,11,12,13,14,15
    pxor %xmm\n, %xmm\n
.endr
.endm
.text
.globl entry
.seh_proc entry
entry:
    subq $456, %rsp
    .seh_stackalloc 456
    save_all 288
    .seh_endprologue
.irp n,6,7,8,9,10,11,12,13,14,15
    movl $\n, %eax
    movd %eax, %xmm\n
    pshufd $0, %xmm\n, %xmm\n
.endr
#ifdef JUMP
    leaq 32(%rsp), %rcx
    movq %rsp, %rdx
    call *__imp___intrinsic_setjmpex(%rip)
    pushfq
    popq %r10
    testl %eax, %eax
    jnz resumed
    clear_all
    leaq 32(%rsp), %rcx
    movl $42, %edx
    call *__imp_longjmp(%rip)
    ud2
resumed:
    cmpl $42, %eax
#else
    call trial
    movq caught_flags(%rip), %r10
    cmpl $0x46483401, %eax
#endif
    jne failed
    // Arithmetic flags are volatile. DF must be clear and IF set.
    andl $0x602, %r10d
    cmpl $0x202, %r10d
    jne failed
.irp n,6,7,8,9,10,11,12,13,14,15
    movl $\n, %eax
    movd %eax, %xmm0
    pshufd $0, %xmm0, %xmm0
    pcmpeqd %xmm\n, %xmm0
    pmovmskb %xmm0, %eax
    cmpl $65535, %eax
    jne failed
.endr
    movl $42, %eax
    jmp done
failed:
    xorl %eax, %eax
done:
.irp n,6,7,8,9,10,11,12,13,14,15
    movdqa 288 + 16*(\n-6)(%rsp), %xmm\n
.endr
    addq $456, %rsp
    ret
.seh_endproc
#ifndef JUMP
.seh_proc clobber
clobber:
    subq $200, %rsp
    .seh_stackalloc 200
    save_all 32
    .seh_endprologue
    clear_all
    call raise_error
    ud2
.seh_endproc
.data
caught_flags: .quad 0
#define REGISTERS
#define entry trial
#include "exception4.S"
#endif
