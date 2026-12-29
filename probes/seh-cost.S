// With -DTIMED return nanoseconds for 4096 successful iterations, zero on
// failure. Otherwise the suite checks the result independently of the time.
.text
.globl entry
.seh_proc entry
entry:
    pushq %rbx
    .seh_pushreg %rbx
    subq $304, %rsp
    .seh_stackalloc 304
    movdqa %xmm6, 288(%rsp)
    .seh_savexmm %xmm6, 288
    .seh_endprologue
#ifdef FIRST
    movl $1, %ebx
    leaq start(%rip), %rcx
    call *__imp_QueryPerformanceCounter(%rip)
repeat:
#else
    // Warm up the runtime and translated code before timing the loop.
    movl $4128, %ebx
repeat:
    cmpl $4096, %ebx
    jne run
    leaq start(%rip), %rcx
    call *__imp_QueryPerformanceCounter(%rip)
run:
#endif
#ifdef JUMP
    leaq 32(%rsp), %rcx
    movq %rsp, %rdx
    call *__imp___intrinsic_setjmpex(%rip)
    testl %eax, %eax
    jnz jumped
    leaq 32(%rsp), %rcx
    movl $42, %edx
    call *__imp_longjmp(%rip)
    ud2
jumped:
    cmpl $42, %eax
#else
    movl $0x4567, payload(%rip)
    pcmpeqd %xmm6, %xmm6
    call trial
    pmovmskb %xmm6, %ecx
    cmpl $65535, %ecx
    jne failed
    cmpl $0x46483401, %eax
#endif
    jne failed
    decl %ebx
    jnz repeat
    leaq stop(%rip), %rcx
    call *__imp_QueryPerformanceCounter(%rip)
    movq stop(%rip), %rax
    subq start(%rip), %rax
#ifndef TIMED
    movl $42, %eax
#endif
    jmp exit_cost
failed:
    xorl %eax, %eax
exit_cost:
    movdqa 288(%rsp), %xmm6
    addq $304, %rsp
    popq %rbx
    ret
.seh_endproc

.data
.balign 8
start: .quad 0
stop: .quad 0
.text

#ifndef JUMP
#define entry trial
#include "exception4.S"
#endif
