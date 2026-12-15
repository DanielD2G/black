#if defined(MAIN)
.data
.balign 16
region: .space 16384
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq region(%rip),%r14
#else
    xorl %ecx,%ecx
    movl $16384,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#endif
    leaq 704(%r14),%r12
#if defined(SPLIT)
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r13
#else
    leaq 4096(%r14),%r13
#endif
    movl $127,8(%r13)
    movl $19,-64(%r12)
    movl $0x3f400000,%eax
    movd %eax,%xmm4
    movl $0x3f000000,%eax
    movd %eax,%xmm5
    movaps %xmm5,%xmm6
    xorps %xmm3,%xmm3
    xorl %edx,%edx
    movl $1600000,%ecx
    jmp 1f
1:
    movl -64(%r12),%eax
#if defined(PRE)
    movl 8(%r13),%ebx
    decl %eax
    andl %ebx,%eax
    mulss %xmm6,%xmm4
#else
    movaps %xmm5,%xmm1
    decl %eax
    movaps %xmm4,%xmm0
    andl 8(%r13),%eax
    mulss %xmm1,%xmm0
#endif
    movl %eax,-64(%r12)
    addl %eax,%edx
#if defined(PRE)
    addss %xmm5,%xmm4
    addss %xmm4,%xmm3
#else
    addss %xmm0,%xmm3
#endif
    decl %ecx
    jne 1b
    movd %xmm3,%eax
    addl %edx,%eax
    addq $40,%rsp
    ret
