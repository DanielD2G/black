.text
.globl entry
entry:
    subq $0x218, %rsp
    movl $7, %eax
    xorl %ecx, %ecx
    cpuid
    testl $0x80, %ecx
    jnz fail
    movabsq $0x1122334455667788, %r10
    movq %r10, %rax
    stc
    rdsspq %r10
    rdsspd %eax
    jnc fail
    jnz fail
    cmpq %r10, %rax
    jne fail
    movabsq $0x1122334455667788, %rdx
    cmpq %rdx, %rax
    jne fail
    movl $1, %eax
    cpuid
    testl $0x1000000, %edx
    jz fail
    movabsq $0x9800000000000000, %r8
    movq %r8, (%rsp)
    movw $0x4003, 8(%rsp)
    movw $0x077f, 10(%rsp)
    movl $0x5f80, 12(%rsp)
    movl $0x12345678, 0x20c(%rsp)
    fldcw 10(%rsp)
    ldmxcsr 12(%rsp)
    fldt (%rsp)
    movq %r8, %xmm15
    fxsave 0x10(%rsp)
    movl 0x2c(%rsp), %eax
    movl 0x28(%rsp), %edx
    andl %eax, %edx
    cmpl $0x5f80, %edx
    jne fail
    cmpb $0x80, 0x14(%rsp)
    jne fail
    cmpq %r8, 0x30(%rsp)
    jne fail
    cmpq %r8, 0x1a0(%rsp)
    jne fail
    fninit
    pxor %xmm15, %xmm15
    movl $0x1f80, 12(%rsp)
    ldmxcsr 12(%rsp)
    fxrstor 0x10(%rsp)
    fnstcw 10(%rsp)
    stmxcsr 12(%rsp)
    cmpw $0x077f, 10(%rsp)
    jne fail
    cmpl $0x5f80, 12(%rsp)
    jne fail
    fxsave64 0x10(%rsp)
    fninit
    pxor %xmm15, %xmm15
    fxrstor64 0x10(%rsp)
    movq %xmm15, %rax
    cmpq %rax, %r8
    jne fail
    movq $0, (%rsp)
    fstpt (%rsp)
    cmpq %r8, (%rsp)
    jne fail
    cmpl $0x12345678, 0x20c(%rsp)
    jne fail
    movl $0x46585356, %eax
    jmp done
fail:
    xorl %eax, %eax
done:
    addq $0x218, %rsp
    ret
