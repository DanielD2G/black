.section .rdata,"dr"
samples:
    .float 1.0,-0.5,0.25,-0.125,0.5,0.625,-0.75,-0.25
blend:
    .float 0.25
gain:
    .float 0.5

.data
output:
    .space 32

.text
.globl entry
entry:
    movl $1000000, %ecx
    leaq samples(%rip), %rdx
    leaq output(%rip), %r8
    xorl %eax, %eax
    xorps %xmm2, %xmm2
    movss blend(%rip), %xmm3
    movss gain(%rip), %xmm4
    xorps %xmm5, %xmm5
1:
    movss (%rdx,%rax,4), %xmm0
    movaps %xmm0, %xmm1
    subss %xmm2, %xmm0
    mulss %xmm3, %xmm0
    addss %xmm0, %xmm2
    mulss %xmm4, %xmm1
    addss %xmm2, %xmm1
    movss %xmm1, (%r8,%rax,4)
    mulss %xmm1, %xmm1
    addss %xmm1, %xmm5
    incl %eax
    andl $7, %eax
    decl %ecx
    jnz 1b
    movd %xmm5, %eax
    xor %edx, %edx
2:
    xorl (%r8,%rdx,4), %eax
    roll $5, %eax
    incl %edx
    cmpl $8, %edx
    jne 2b
    ret
