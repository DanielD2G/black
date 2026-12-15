.text
.globl entry
entry:
    subq $16, %rsp
    movq $-1, %rax
    movl $1, %edx
    shldq $1, %rdx, %rax
    jnc fail
    jo fail
    cmpq $-2, %rax
    jne fail
    movntiq %rax, (%rsp)
    sfence
    movl $63, %ecx
    shrdq %cl, %rdx, (%rsp)
    jnc fail
    cmpq $3, (%rsp)
    jne fail
    movnti %edx, (%rsp)
    sfence
    movl $0x8000, %edx
    shldw $1, %dx, (%rsp)
    cmpq $3, (%rsp)
    jne fail
    movq $-1, %rax
    movl $32, %ecx
    stc
    shrdl %cl, %edx, %eax
    jnc fail
    shrq $32, %rax
    jnz fail
    movl $0x53484654, %eax
    addq $16, %rsp
    ret
fail:
    xorl %eax, %eax
    addq $16, %rsp
    ret
