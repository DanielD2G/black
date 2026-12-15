.text
.globl entry
entry:
    subq $24, %rsp
    movl $1000000, %ecx
    movl $0x3f000000, 4(%rsp)
    fldz
1:
    movl %ecx, (%rsp)
    fildl (%rsp)
    fmuls 4(%rsp)
    faddp
    decl %ecx
    jnz 1b
    fistpq 8(%rsp)
    movabsq $250000250000, %rdx
    xorl %eax, %eax
    cmpq %rdx, 8(%rsp)
    jne 2f
    movl $42, %eax
2:
    addq $24, %rsp
    ret
