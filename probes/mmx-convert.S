.section .rdata,"dr"
.balign 16
doubles:
    .double 2147483647.75, -2147483648.75
singles:
    .float 123456.75, -12345.5
.text
.globl entry
entry:
    subq $40,%rsp
    movaps doubles(%rip),%xmm0
    movq singles(%rip),%xmm1
    movl $250000,%ecx
    pxor %mm4,%mm4
1:
    cvtpd2pi %xmm0,%mm0
    cvttpd2pi doubles(%rip),%mm1
    cvtps2pi %xmm1,%mm2
    cvttps2pi singles(%rip),%mm3
    paddd %mm0,%mm4
    psubd %mm1,%mm4
    paddd %mm2,%mm4
    psubd %mm3,%mm4
    decl %ecx
    jnz 1b
    movq %mm4,%rax
    emms
    stmxcsr (%rsp)
    movl (%rsp),%edx
    xorq %rdx,%rax
    addq $40,%rsp
    ret
