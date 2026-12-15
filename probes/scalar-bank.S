.section .rdata,"dr"
.balign 16
bank:
    .rept 32
    .float 0.5, -0.375, 0.0625, 0.625, 0.25, 1.5, -0.5, 0.375
    .endr
.text
.globl entry
entry:
    leaq bank(%rip),%r10
    movl $1200000,%ecx
    xorl %edx,%edx
    xorps %xmm6,%xmm6
    xorps %xmm7,%xmm7
    jmp 1f
1:
    movss  4(%r10,%rdx,4),%xmm12
    movss  0(%r10,%rdx,4),%xmm10
    movss 32(%r10,%rdx,4),%xmm5
    movss 36(%r10,%rdx,4),%xmm2
#if defined(WEIGHTS)
    mulss 20(%r10,%rdx,4),%xmm12
    mulss 16(%r10,%rdx,4),%xmm10
    mulss 52(%r10,%rdx,4),%xmm5
    mulss 48(%r10,%rdx,4),%xmm2
#else
    movss 20(%r10,%rdx,4),%xmm13
    movss 16(%r10,%rdx,4),%xmm8
    movss 52(%r10,%rdx,4),%xmm1
    movss 48(%r10,%rdx,4),%xmm14
    mulss %xmm13,%xmm12
    mulss %xmm8,%xmm10
    mulss %xmm1,%xmm5
    mulss %xmm14,%xmm2
#endif
    addss %xmm5,%xmm10
    addss %xmm2,%xmm12
    addss %xmm10,%xmm6
    addss %xmm12,%xmm7
    addl $6,%edx
    andl $127,%edx
    decl %ecx
    jne 1b
    addss %xmm7,%xmm6
    movd %xmm6,%eax
    ret
