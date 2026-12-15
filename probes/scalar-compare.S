.section .rdata,"dr"
.balign 16
levels:
#if defined(DOUBLE)
    .double 0.25,-0.5,0.75,0.5,1.25,0.0,-0.375,0.625
    .double 0.375
#else
    .float 0.25,-0.5,0.75,0.5,1.25,0.0,-0.375,0.625
    .float 0.375
#endif

.text
.globl entry
entry:
    leaq levels(%rip),%rsi
    xorl %edx,%edx
    xorl %eax,%eax
    xorl %r8d,%r8d
    movl $950000,%ecx
#if defined(DOUBLE)
    movsd 32(%rsi),%xmm6
#else
    movss 32(%rsi),%xmm6
#endif
    xorps %xmm4,%xmm4
    jmp 1f
1:
#if defined(DOUBLE)
    movsd (%rsi,%rdx,8),%xmm3
    mulsd %xmm3,%xmm3
    ucomisd %xmm6,%xmm3
    seta %al
    addl %eax,%r8d
#else
    movss (%rsi,%rdx,4),%xmm3
    mulss %xmm3,%xmm3
#if defined(MEMORY)
    ucomiss 32(%rsi),%xmm3
#elif defined(VEX)
    vucomiss %xmm6,%xmm3
#else
    comiss %xmm6,%xmm3
#endif
    jbe 2f
    addss %xmm3,%xmm4
2:
#endif
    addl $3,%edx
    andl $7,%edx
    decl %ecx
    jne 1b
#if defined(DOUBLE)
    movl %r8d,%eax
#else
    movd %xmm4,%eax
#endif
    ret
