.data
.balign 16
field:
    .rept 32
    .float 0.5, -0.375, 0.0625, 0.625, 0.25, 1.5, -0.5, 0.375
    .endr
dest: .space 1024
limit: .float 0.75
gain: .float 0.5
.text
.globl entry
entry:
    leaq field(%rip),%r10
    leaq dest(%rip),%r11
    movl $900000,%ecx
    xorl %edx,%edx
    movss limit(%rip),%xmm6
    movss gain(%rip),%xmm7
    xorps %xmm3,%xmm3
    jmp 1f
1:
    movss 4(%r10,%rdx,4),%xmm5
    movss (%r10,%rdx,4),%xmm2
    mulss %xmm5,%xmm5
    mulss %xmm2,%xmm2
    addss %xmm5,%xmm2
    comiss %xmm6,%xmm2
    jbe 2f
    mulss %xmm7,%xmm2
2:
    movaps %xmm2,%xmm12
    mulss 4(%r10,%rdx,4),%xmm2
    mulss (%r10,%rdx,4),%xmm12
    movss %xmm2,4(%r11,%rdx,4)
    movss %xmm12,(%r11,%rdx,4)
    addss %xmm2,%xmm3
    addss %xmm12,%xmm3
    addl $6,%edx
    andl $255,%edx
    decl %ecx
    jne 1b
    movd %xmm3,%eax
    ret
