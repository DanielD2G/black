.text
.globl entry
.seh_proc entry
entry:
    subq $472, %rsp
    .seh_stackalloc 472
    .seh_handler cleanup, @unwind, @except
    .seh_endprologue
#ifdef REPEAT
    movl $10000, 36(%rsp)
again:
#endif
    movl $0, 32(%rsp)
    movq %rsp, %rcx
    leaq resume(%rip), %rdx
    leaq 320(%rsp), %r8
    movabsq $0x10000002a, %r9
    leaq 48(%rsp), %rax
    movq %rcx, (%rax)
    movq $77, 8(%rax)
    movq %rsp, 16(%rax)
    movq %rdx, 80(%rax)
    movq $0x1f80, 88(%rax)
    movw $0x37f, 92(%rax)
    movq $123, 96(%rax)
    movq $0, 104(%rax)
    movl $0x80000026, (%r8)
    movl $0, 4(%r8)
    movq $1, 24(%r8)
    movq %rax, 32(%r8)
    call nested
    ud2
resume:
    cmpl $12, 32(%rsp)
    jne fail
    movabsq $0x10000002a, %rdx
    cmpq %rdx, %rax
    jne fail
    cmpq $77, %rbx
    jne fail
    movq %xmm6, %rcx
    cmpq $123, %rcx
    jne fail
#ifdef REPEAT
    subl $1, 36(%rsp)
    jne again
#endif
    movl $0x4a554d50, %eax
    addq $472, %rsp
    ret
fail:
    xorl %eax, %eax
    addq $472, %rsp
    ret
    .seh_handlerdata
    .long 0x22
    .text
.seh_endproc

.seh_proc nested
nested:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_handler cleanup, @unwind
    .seh_endprologue
    xorq %rbx, %rbx
    pxor %xmm6, %xmm6
    call *__imp_RtlUnwind(%rip)
    ud2
    .seh_handlerdata
    .long 2
    .text
.seh_endproc

cleanup:
    cmpq %rdx, 24(%r9)
    jne bad
    cmpq %r8, 40(%r9)
    jne bad
    cmpq %rdx, 152(%r8)
    jne bad
    movq 248(%r8), %r10
    cmpq %r10, (%r9)
    jne bad
    leaq resume(%rip), %r10
    cmpq %r10, 32(%r9)
    jne bad
    movq 56(%r9), %r10
    movl (%r10), %r10d
    cmpl %r10d, 4(%rcx)
    jne bad
    movq 32(%rcx), %rax
    movq (%rax), %rax
    imull $10, 32(%rax), %r11d
    andl $32, %r10d
    shrl $5, %r10d
    leal 1(%r10,%r11), %r11d
    movl %r11d, 32(%rax)
    movl $1, %eax
    ret
bad:
    xorl %eax, %eax
    ret
