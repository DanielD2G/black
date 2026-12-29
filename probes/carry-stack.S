.text
.globl entry
entry:
#ifdef STACK_LOOP
    movq %rsp, %r11
    movl $1000000, %ecx
    xorl %eax, %eax
1:
    call leaf
    decl %ecx
    jnz 1b
    cmpq %r11, %rsp
    jne fail
    ret
leaf:
    pushq %rcx
    popq %rdx
    addq %rdx, %rax
    ret
#else
    movq %rsp, %r11
    pushq %rsp
    popq %rax
    cmpq %r11, %rax
    jne fail

    pushq $0x11223344
    pushq $0x55667788
    popq (%rsp)
    popq %rax
    cmpq $0x55667788, %rax
    jne fail
    pushw $-128
    popw %ax
    cmpq $0x5566ff80, %rax
    jne fail
    pushw $0xcd5
    popfw
    pushfw
    popw %ax
    cld
    cmpw $0xed7, %ax
    jne fail

    movq $-1, %rdx
    movl $0x7fffffff, %eax
    addl $1, %eax
    stc
    movl $0, %eax
    adcxq %rax, %rdx
    adoxq %rax, %rax
    jnc fail
    jo fail
    testq %rdx, %rdx
    jnz fail
    cmpq $1, %rax
    jne fail

    pushq $-1
    stc
    lock adcq $0, (%rsp)
    jnc fail
    jnz fail
    lock sbbq $0, (%rsp)
    jnc fail
    jz fail
    lock notq (%rsp)
    jnc fail
    jz fail
    lock negw (%rsp)
    jc fail
    jnz fail
    popq %rdx
    testq %rdx, %rdx
    jnz fail
    cmpq %r11, %rsp
    jne fail
    movl $0x43525931, %eax
    ret
#endif
fail:
    movq %r11, %rsp
    xorl %eax, %eax
    ret
