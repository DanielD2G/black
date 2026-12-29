.text
.globl entry
.seh_proc entry
entry:
    pushq %r12
    .seh_pushreg %r12
    subq $1792, %rsp
    .seh_stackalloc 1792
    movaps %xmm6, 1776(%rsp)
    .seh_savexmm %xmm6, 1776
    .seh_endprologue
    movq $0x76543210, %r12
    movq %r12, %xmm6
    movq %rsp, 56(%rsp)
    movq %rsp, %rcx
    leaq resume(%rip), %rdx
    movabsq $0x10000002a, %r9
    xorq %r8, %r8
#if defined(JUMP) || defined(RECORD) || defined(BADRECORD)
    leaq 320(%rsp), %r8
    movq $0, 0(%r8)
    movq $0, 8(%r8)
    movq $0, 16(%r8)
    movq $0, 24(%r8)
#ifdef JUMP
    movl $0x80000026, 0(%r8)
    movl $1, 24(%r8)
    leaq 64(%rsp), %rax
    movq %rax, 32(%r8)
    movq %rsp, 0(%rax)
    movq %rbx, 8(%rax)
    movq %rsp, 16(%rax)
    movq %rbp, 24(%rax)
    movq %rsi, 32(%rax)
    movq %rdi, 40(%rax)
    movq $0x2468ace, 48(%rax)
    movq %r13, 56(%rax)
    movq %r14, 64(%rax)
    movq %r15, 72(%rax)
    movq %rdx, 80(%rax)
    stmxcsr 88(%rax)
    fnstcw 92(%rax)
    movq $0x13579ab, 96(%rax)
    movq $0, 104(%rax)
    movaps %xmm7, 112(%rax)
    movaps %xmm8, 128(%rax)
    movaps %xmm9, 144(%rax)
    movaps %xmm10, 160(%rax)
    movaps %xmm11, 176(%rax)
    movaps %xmm12, 192(%rax)
    movaps %xmm13, 208(%rax)
    movaps %xmm14, 224(%rax)
    movaps %xmm15, 240(%rax)
#ifdef BADJUMP
    addq $16, 16(%rax)
#endif
#elif defined(BADRECORD)
    movl $0xe0420001, 0(%r8)
#else
    movl $0xc0000027, 0(%r8)
#endif
#endif
#ifdef BADTARGET
    leaq separate(%rip), %rdx
#endif
    call nested
    ud2
resume:
#ifdef HANDLER
    cmpl $1, 48(%rsp)
    jne failure
#endif
    movabsq $0x10000002a, %r10
    cmpq %r10, %rax
    jne failure
    cmpq %rsp, 56(%rsp)
    jne failure
    leaq 512(%rsp), %r11
    cmpl $0x10000f, 48(%r11)
    jne failure
    cmpq %r10, 120(%r11)
    jne failure
    cmpq %rsp, 152(%r11)
    jne failure
    cmpq %r12, 216(%r11)
    jne failure
#ifdef BADTARGET
    leaq separate(%rip), %r10
#else
    leaq resume(%rip), %r10
#endif
    cmpq %r10, 248(%r11)
    jne failure
    movq %xmm6, %r10
    cmpq %r10, 512(%r11)
    jne failure
#if defined(JUMP) || defined(RECORD)
    cmpl $2, 324(%rsp)
    jne failure
#endif
#ifdef JUMP
    cmpq $0x2468ace, %r12
    jne failure
    cmpq $0x13579ab, %r10
    jne failure
    movl $0x5545584a, %eax
#else
    cmpq $0x76543210, %r12
    jne failure
    cmpq %r12, %r10
    jne failure
    movl $0x55455831, %eax
#endif
    jmp done
failure:
    movl $1, %eax
done:
    movaps 1776(%rsp), %xmm6
    addq $1792, %rsp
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
#ifdef HANDLER
    .seh_handler handler, @unwind
#endif
    .seh_endprologue
    movq $0x1020304, %r12
    pcmpeqd %xmm6, %xmm6
    leaq 512(%rcx), %rax
    movq %rax, 32(%rsp)
#ifdef HISTORY
    movq %rax, 40(%rsp)
#else
    movq $0, 40(%rsp)
#endif
#ifdef BADFRAME
    subq $8, %rcx
#endif
#ifdef HANDLER
    movl $0, 48(%rcx)
#endif
    call *__imp_RtlUnwindEx(%rip)
    ud2
#ifdef HANDLER
    .seh_handlerdata
    .long 0
    .text
#endif
.seh_endproc
separate:
    jmp resume
handler:
    // The flag combination still needs a Windows reference run.
    cmpl $2, 4(%rcx)
    jne failed_handler
    cmpl $0xc0000027, (%rcx)
    jne failed_handler
    cmpq %r8, 40(%r9)
    jne failed_handler
    movl $1, 160(%rdx)
    movl $1, %eax
    ret
failed_handler:
    ud2
