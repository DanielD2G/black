#if defined(MAIN)
.data
.balign 16
record: .space 4096
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq record(%rip),%r12
#else
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    testq %rax,%rax
    jz 9f
    movq %rax,%r12
#endif
#if defined(SPLIT)
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    testq %rax,%rax
    jz 9f
    movq %rax,%r13
#else
    leaq 192(%r12),%r13
#endif
#if defined(INVERSE)
    movq %r13,%r14
    leaq 192(%r12),%r13
#elif defined(TRIPLE)
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    testq %rax,%rax
    jz 9f
    movq %rax,%r14
#else
    movq %r12,%r14
#endif
    movq %r13,16(%r12)
    leaq 128(%r13),%rax
    movq %rax,24(%r12)
    movl $0x3e000000,64(%r12)
    movl $0x3f400000,68(%r12)
    movl $0x3f000000,72(%r12)
    movl $0x3e800000,76(%r12)
    movl $0x3f000000,0(%r13)
    movl $0x40000000,4(%r13)
    movl $0x3f800000,128(%r13)
    movl $0x3f400000,132(%r13)
    movl $0x3f000000,72(%r14)
    movl $0x3e800000,76(%r14)
    xorps %xmm0,%xmm0
    xorps %xmm1,%xmm1
#if defined(LONG)
    movl $200000,%ecx
#else
    movl $800000,%ecx
#endif
    xorl %edx,%edx
    jmp 1f
1:
#if defined(LONG)
    .rept 4
#endif
    .irp pos,0,8
    movq 16+\pos(%r12),%rdi
#if defined(FILTER)
    movss 64+\pos(%r12),%xmm3
    mulss 0(%rdi),%xmm3
    movss 68+\pos(%r12),%xmm4
    mulss 4(%rdi),%xmm4
    addss %xmm3,%xmm0
    addss %xmm4,%xmm1
#elif defined(INDEXED)
    movss (%rdi,%rdx,4),%xmm3
    mulss 64+\pos(%r12),%xmm3
    addss %xmm3,%xmm0
    xorl $1,%edx
#elif defined(MIX)
    movss 0(%rdi),%xmm3
    mulss 72(%r14,%rdx,4),%xmm3
    mulss 64+\pos(%r12),%xmm3
    addss %xmm3,%xmm0
    xorl $1,%edx
#else
    movss 0(%rdi),%xmm3
    mulss 64+\pos(%r12),%xmm3
    addss %xmm3,%xmm0
#endif
    .endr
#if defined(LONG)
    .endr
#endif
    decl %ecx
    jne 1b
    addss %xmm1,%xmm0
    movd %xmm0,%eax
9:
    addq $40,%rsp
    ret
