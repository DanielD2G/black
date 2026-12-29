.text
.globl entry
entry:
    subq $40, %rsp
    movabsq $0x8000000000000000, %r8
    movq %r8, (%rsp)
    movw $0x403e, 8(%rsp)
    movw $0x403e, 24(%rsp)
    movl $1000000, %ecx
    xorl %eax, %eax
1:
    leaq (%r8,%rcx), %r9
    movq %r9, 16(%rsp)
    fldt (%rsp)
    fldt 16(%rsp)
    fprem
    fstpt 16(%rsp)
    ffree %st(0)
    fincstp
    addq 16(%rsp), %rax
    rolq $7, %rax
    movzwl 24(%rsp), %edx
    xorq %rdx, %rax
    movw $0x403e, 24(%rsp)
    decl %ecx
    jnz 1b
    addq $40, %rsp
    ret
