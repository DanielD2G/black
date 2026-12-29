#if defined(MAIN)
.data
.balign 16
arena: .space 24576
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq arena(%rip),%r14
#else
    xorl %ecx,%ecx
    movl $24576,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#endif
    leaq 512(%r14),%r12
#if defined(SPLIT)
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r13
#else
    leaq 8192(%r14),%r13
#endif
    movl $255,12(%r13)
    movl $7,8(%r12)
    movl $127,16(%r12)
    xorl %edx,%edx
    movl $0x3e100000,%eax
0:
    movl %eax,4096(%r14,%rdx,4)
    addl $371,%eax
    incl %edx
    cmpl $256,%edx
    jne 0b
    movl $0x3f200000,%eax
    movd %eax,%xmm4
    movl $0x3f000000,%eax
    movd %eax,%xmm5
    movl $480000,%ecx
    xorps %xmm7,%xmm7
    jmp 1f
1:
    movl 8(%r12),%eax
    movaps %xmm4,%xmm2
    decl %eax
    movaps %xmm5,%xmm3
    andl 12(%r13),%eax
    mulss %xmm2,%xmm3
    movl %eax,8(%r12)
    movss 4096(%r14,%rax,4),%xmm0
    mulss %xmm3,%xmm0
    testb $1,%cl
    jz 2f
    addss %xmm3,%xmm0
2:
    movl 16(%r12),%eax
    movl 12(%r13),%ebx
    decl %eax
    andl %ebx,%eax
    mulss %xmm4,%xmm0
    movl %eax,16(%r12)
    movss 4096(%r14,%rax,4),%xmm1
    mulss %xmm1,%xmm0
    addss %xmm0,%xmm7
    movss %xmm0,16384(%r14,%rax,4)
    decl %ecx
    jne 1b
    movd %xmm7,%eax
    addl 8(%r12),%eax
    xorl 16(%r12),%eax
    addq $40,%rsp
    ret
