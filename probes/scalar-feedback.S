.data
.balign 16
coefficients: .float 0.75,0.125,0.875,0.25
.text
.globl entry
entry:
    leaq coefficients(%rip),%rsi
    movl $1100000,%ecx
    xorl %edx,%edx
    xorps %xmm7,%xmm7
    movups (%rsi),%xmm0
    movss 4(%rsi),%xmm5
    movss 8(%rsi),%xmm6
    movss 12(%rsi),%xmm4
    jmp 1f
1:
#if defined(INDEXED)
    mulss (%rsi,%rdx,4),%xmm0
#else
    mulss %xmm6,%xmm0
#endif
    movaps %xmm0,%xmm1
    addss %xmm5,%xmm1
    mulss %xmm6,%xmm1
    movaps %xmm1,%xmm0
    subss %xmm4,%xmm0
    addss %xmm0,%xmm7
    incl %edx
    andl $3,%edx
    decl %ecx
    jne 1b
    movd %xmm7,%eax
    ret
