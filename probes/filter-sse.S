.section .rdata,"dr"
input:
    .float 0.5,-0.75,0.375,1.0,-0.5,0.25,-1.0,0.125
active:
    .byte 1,0,1,1,0,1,1,0
dry:
    .float 0.75
wet:
    .float 0.25
offset:
    .float 0.03125

.data
history:
    .space 32
cursor:
    .long 0

.text
.globl entry
entry:
    movl $1000000, %ecx
    leaq input(%rip), %r8
    leaq history(%rip), %r9
    leaq active(%rip), %r10
    movss dry(%rip), %xmm3
    movss wet(%rip), %xmm4
    movss offset(%rip), %xmm5
    xorl %edx, %edx
1:
    movl cursor(%rip), %eax
    decl %eax
    andl $7, %eax
    movl %eax, cursor(%rip)
    cmpb $0, (%r10,%rdx)
    movss (%r8,%rdx,4), %xmm0
    je 2f
    movaps %xmm4, %xmm1
    mulss (%r9,%rax,4), %xmm1
    mulss %xmm3, %xmm0
    addss %xmm1, %xmm0
2:
    testb $1, %dl
    jz 3f
    movaps %xmm3, %xmm2
    jmp 4f
3:
    movaps %xmm4, %xmm2
4:
    mulss %xmm0, %xmm2
    addss %xmm5, %xmm2
    mulss %xmm2, %xmm2
    movss %xmm2, (%r9,%rax,4)
    incl %edx
    andl $7, %edx
    decl %ecx
    jnz 1b
    xorl %eax, %eax
5:
    xorl (%r9,%rdx,4), %eax
    roll $7, %eax
    incl %edx
    cmpl $8, %edx
    jne 5b
    ret
