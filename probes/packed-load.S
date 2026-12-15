#if !defined(SPARSE)
.data
.balign 16
weights:
    .space 65536
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(SPARSE)
    xorl %ecx,%ecx
    movl $65536,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#else
    leaq weights(%rip),%r14
#endif
    movl $4096,%ecx
    xorl %edx,%edx
    movl $0x3e000000,%eax
1:
    movl %eax,(%r14,%rdx)
    addl $7,%eax
    addl $16,%edx
    decl %ecx
    jne 1b
    movl $1500000,%ecx
    xorl %edx,%edx
    xorps %xmm0,%xmm0
    xorps %xmm1,%xmm1
2:
    movups (%r14,%rdx),%xmm2
    mulps 16(%r14,%rdx),%xmm2
    movaps 32(%r14,%rdx),%xmm3
    mulps 48(%r14,%rdx),%xmm3
    addps %xmm2,%xmm0
    addps %xmm3,%xmm1
    addl $64,%edx
    andl $65535,%edx
    decl %ecx
    jne 2b
    addps %xmm1,%xmm0
    movd %xmm0,%eax
    addq $40,%rsp
    ret
