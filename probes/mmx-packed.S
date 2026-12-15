.text
.globl entry
entry:
    movabsq $0x80007fffff01abcd, %rax
    movq %rax, %mm0
    movabsq $0x0103ff85067e0400, %rax
    movq %rax, %mm1
    movabsq $0x0053ffe17ff38001, %rax
    movq %rax, %mm2
    movl $1000000, %ecx
1:
    paddw %mm2, %mm0
    movq %mm0, %mm3
    pshufb %mm1, %mm3
    pmaddwd %mm2, %mm3
    pxor %mm3, %mm0
    pshufw $0x39, %mm0, %mm0
    decl %ecx
    jnz 1b
    movq %mm0, %rax
    emms
    ret
