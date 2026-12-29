.data
.balign 16
table: .long 0x3f000000,0x3e800000,0x3f100000,0x3f200000
.text
.globl entry
entry:
    leaq table(%rip),%rdi
    movl $1300000,%ecx
    movss (%rdi),%xmm0
    movss 4(%rdi),%xmm2
    movss 8(%rdi),%xmm5
    movss 12(%rdi),%xmm6
    xorps %xmm7,%xmm7
    xorl %edx,%edx
1:
    addss %xmm5,%xmm0
#if defined(STAGGERED)
    addss %xmm6,%xmm2
    mulss %xmm5,%xmm0
    mulss %xmm6,%xmm2
    subss %xmm6,%xmm0
    addss %xmm5,%xmm2
#elif defined(INDEXED)
    mulss (%rdi,%rdx,4),%xmm0
    addss 8(%rdi),%xmm0
    mulss (%rdi,%rdx,4),%xmm0
    addss 4(%rdi),%xmm0
    subss (%rdi,%rdx,4),%xmm0
    incl %edx
    andl $3,%edx
#else
    mulss (%rdi),%xmm0
    mulss 8(%rdi),%xmm0
    addss 4(%rdi),%xmm0
    addss 12(%rdi),%xmm0
#endif
    addss %xmm0,%xmm7
    addss %xmm2,%xmm7
    decl %ecx
    jne 1b
    movd %xmm7,%eax
    ret
