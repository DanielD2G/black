#if defined(MAIN)
.data
.balign 16
channels:
    .space 16384
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq channels(%rip),%r14
#else
    xorl %ecx,%ecx
    movl $16384,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#endif
    movl $2048,%ecx
    xorl %edx,%edx
    movl $0x3e800000,%eax
1:
    movl %eax,(%r14,%rdx)
    addl $319,%eax
    addl $4,%edx
    decl %ecx
    jne 1b
    movl $1000000,%ecx
    xorl %eax,%eax
    xorps %xmm2,%xmm2
    xorps %xmm3,%xmm3
2:
    movss 4(%r14,%rax,8),%xmm0
    movss (%r14,%rax,8),%xmm1
#if defined(PAIR)
    mulss 4096(%r14,%rax,8),%xmm0
    mulss 4100(%r14,%rax,8),%xmm1
#else
    mulss %xmm0,%xmm0
    mulss %xmm1,%xmm1
#endif
    leaq 8192(%r14,%rax,8),%r13
    movss %xmm0,4(%r13)
    movss %xmm1,(%r13)
    addss %xmm0,%xmm2
    addss %xmm1,%xmm3
    incl %eax
    andl $511,%eax
    decl %ecx
    jne 2b
    addss %xmm2,%xmm3
    movd %xmm3,%eax
    addq $40,%rsp
    ret
