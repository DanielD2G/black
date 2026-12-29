.text
.globl entry
entry:
    subq $312, %rsp
    movl $65536, %r12d
loop:
    leaq 48(%rsp), %rcx
    movq %rsp, %rdx
    movq %r12, %xmm6
    movq %rsp, %xmm15
    stmxcsr 32(%rsp)
    fnstcw 36(%rsp)
    call *__imp___intrinsic_setjmp(%rip)
resume:
    testl %eax, %eax
    jnz restored
    cmpq %rsp, 48(%rsp)
    jne fail
    cmpq %rsp, 48+16(%rsp)
    jne fail
    cmpq %r12, 48+48(%rsp)
    jne fail
    leaq resume(%rip), %rdx
    cmpq %rdx, 48+80(%rsp)
    jne fail
    movl 32(%rsp), %edx
    cmpl %edx, 48+88(%rsp)
    jne fail
    movw 36(%rsp), %dx
    cmpw %dx, 48+92(%rsp)
    jne fail
    cmpq %r12, 48+96(%rsp)
    jne fail
    cmpq %rsp, 48+240(%rsp)
    jne fail
    decl %r12d
    jnz loop
    leaq 48(%rsp), %rcx
    xorl %edx, %edx
    pxor %xmm6, %xmm6
    pxor %xmm15, %xmm15
    subq $64, %rsp
    call *__imp_longjmp(%rip)
    ud2
restored:
    cmpl $1, %eax
    jne fail
    cmpq $1, %r12
    jne fail
    movq %xmm6, %rdx
    cmpq %r12, %rdx
    jne fail
    movq %xmm15, %rdx
    cmpq %rsp, %rdx
    jne fail
    movl $42, %eax
    jmp done
fail:
    movl $1, %eax
done:
    addq $312, %rsp
    ret
