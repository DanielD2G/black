#ifndef ITERATIONS
#define ITERATIONS 1
#endif
.text
.globl entry
.seh_proc entry
entry:
    pushq %r12
    .seh_pushreg %r12
    subq $1600, %rsp
    .seh_stackalloc 1600
    movaps %xmm6, 1584(%rsp)
    .seh_savexmm %xmm6, 1584
    .seh_endprologue
    movl $ITERATIONS, 88(%rsp)
again:
    movq $0x76543210, %r12
    movq %r12, %xmm6
    movq %rsp, %rcx
    call nested
returned:
    testl %eax, %eax
    jnz done
    subl $1, 88(%rsp)
    jnz again
    movl $0x554e5744, %eax
done:
    movaps 1584(%rsp), %xmm6
    addq $1600, %rsp
    popq %r12
    ret
.seh_endproc

.seh_proc nested
nested:
    pushq %r12
    .seh_pushreg %r12
    subq $96, %rsp
    .seh_stackalloc 96
    movaps %xmm6, 64(%rsp)
    .seh_savexmm %xmm6, 64
    .seh_handler handler, @except
    .seh_endprologue
    movq %rcx, %r12
    pcmpeqd %xmm6, %xmm6
    leaq 352(%r12), %rcx
    movq $0x13579bdf, %rax
    stc
    call *__imp_RtlCaptureContext(%rip)
captured:
    movl $1, %eax
    leaq 352(%r12), %r10
    cmpl $0x10000f, 48(%r10)
    jne finish
    testb $1, 68(%r10)
    jz finish
    cmpq $0x13579bdf, 120(%r10)
    jne finish
    cmpq %r10, 128(%r10)
    jne finish
    cmpq %rsp, 152(%r10)
    jne finish
    cmpq %r12, 216(%r10)
    jne finish
    cmpq $-1, 512(%r10)
    jne finish
    cmpq $-1, 520(%r10)
    jne finish
    leaq captured(%rip), %rcx
    cmpq %rcx, 248(%r10)
    jne finish
    leaq 80(%r12), %rdx
    xorl %r8d, %r8d
    call *__imp_RtlLookupFunctionEntry(%rip)
    movq %rax, %r9
    movl $2, %eax
    testq %r9, %r9
    jz finish
    leaq 352(%r12), %rcx
    movq %rcx, 32(%rsp)
    leaq 64(%r12), %rcx
    movq %rcx, 40(%rsp)
    leaq 72(%r12), %rcx
    movq %rcx, 48(%rsp)
    leaq 96(%r12), %rcx
    movq %rcx, 56(%rsp)
    movq $-1, 96(%r12)
    movl $1, %ecx
    movq 80(%r12), %rdx
    leaq captured(%rip), %r8
    call *__imp_RtlVirtualUnwind(%rip)
    leaq handler(%rip), %r10
    cmpq %rax, %r10
    movl $3, %eax
    jne finish
    movq 64(%r12), %r10
    cmpl $0x61746164, (%r10)
    jne finish
    cmpq %rsp, 72(%r12)
    jne finish
    cmpq $-1, 96(%r12)
    jne finish
    leaq 64(%rsp), %r10
    cmpq %r10, 144(%r12)
    jne finish
    leaq 96(%rsp), %r10
    cmpq %r10, 320(%r12)
    jne finish
    leaq 352(%r12), %r10
    movl $4, %eax
    cmpq %r12, 152(%r10)
    jne finish
    cmpq $0x76543210, 216(%r10)
    jne finish
    leaq returned(%rip), %rax
    cmpq %rax, 248(%r10)
    movl $5, %eax
    jne finish
    cmpq $0x76543210, 512(%r10)
    jne finish
    cmpq $0, 520(%r10)
    jne finish
    movq %xmm6, %rcx
    cmpq $-1, %rcx
    jne finish
    xorl %eax, %eax
finish:
    movaps 64(%rsp), %xmm6
    addq $96, %rsp
    popq %r12
    ret
    .seh_handlerdata
    .long 0x61746164
    .text
.seh_endproc

handler:
    movl $1, %eax
    ret
