.section .rdata,"dr"
enabled:
    .byte 1,0,0,1,1,0,1,0,1
weights:
    .float 0.25,0.5,-0.25,1.0,-0.5,-0.75,1.0,0.125

.text
.globl entry
entry:
    movl $1000000, %ecx
    leaq enabled(%rip), %rdx
    leaq weights(%rip), %r8
    xorps %xmm0, %xmm0
    xorps %xmm1, %xmm1
    xorl %eax, %eax
1:
    cmpb $0, (%rdx,%rax)
    movss (%r8,%rax,4), %xmm2
    je 2f
    addss %xmm2, %xmm0
2:
    cmpb $0, 1(%rdx,%rax)
    je 3f
    mulss %xmm2, %xmm2
    addss %xmm2, %xmm1
3:
    incl %eax
    andl $7, %eax
    decl %ecx
    jnz 1b
    addss %xmm1, %xmm0
    movd %xmm0, %eax
    ret
