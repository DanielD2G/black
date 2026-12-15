#if !defined(SPARSE)
.data
.balign 16
state:
    .space 8192
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(SPARSE)
    xorl %ecx,%ecx
    movl $8192,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#else
    leaq state(%rip),%r14
#endif
    leaq 2048(%r14),%r12
#if defined(SPLIT)
    xorl %ecx,%ecx
    movl $8192,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r13
#else
    leaq 4096(%r14),%r13
#endif
    movl $0x3f000000,4(%r14)
    movl $0x3e800000,8(%r14)
    movl $0x3c000000,12(%r14)
    movl $0x3f400000,16(%r14)
    movl $0x3e000000,20(%r14)
    movl $1,24(%r14)
    movl $0,28(%r14)
    movl $0x3e800000,32(%r14)
    movl $0x3f000000,36(%r14)
    movl $64,40(%r14)
    movl $0x3c200000,44(%r14)
    movl $0x3e900000,48(%r14)
    movl $0x3e000000,52(%r14)
    movl $500000,%ecx
    xorl %edx,%edx
    jmp 1f
1:
    movl (%r14),%eax
    incl %eax
    andl $127,%eax
    movl %eax,(%r14)
    movss (%r12,%rax,4),%xmm0
    mulss 4(%r14),%xmm0
    cmpb $0,24(%r14)
    je 2f
    movss (%r13,%rax,4),%xmm1
    mulss 8(%r14),%xmm1
    addss %xmm1,%xmm0
    addss 12(%r14),%xmm0
2:
    testb $1,%al
    je 3f
    movss 16(%r14),%xmm2
    jmp 4f
3:
    movss 20(%r14),%xmm2
4:
    movaps %xmm0,%xmm3
    mulss %xmm2,%xmm0
    mulss 32(%r14),%xmm3
    addss 36(%r14),%xmm0
    movss %xmm0,(%r12,%rax,4)
    movl 28(%r14),%ebx
    addl 40(%r14),%ebx
    andl $127,%ebx
    movl %ebx,28(%r14)
    movss (%r12,%rbx,4),%xmm1
    mulss 44(%r14),%xmm1
    addss %xmm1,%xmm3
    mulss 48(%r14),%xmm3
    addss 52(%r14),%xmm3
    movss %xmm3,(%r13,%rax,4)
    movd %xmm3,%ebx
    xorl %ebx,%edx
    roll $3,%edx
    decl %ecx
    jne 1b
    movl %edx,%eax
    addq $40,%rsp
    ret
