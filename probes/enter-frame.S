.text
.globl entry
entry:
    movq %rsp, %r11
    movq %rbp, %r10
    leaq arena+65536(%rip), %rax
    andq $-65536, %rax
    addq $4096, %rax
    movq %rax, %rsp
    leaq 128(%rax), %rbp
#ifdef BADFRAME
    movq $1, %rbp
    enterq $16, $2
    ud2
#elif defined(LEAVE_ONLY)
    movabsq $0x1122334455667788, %rcx
    movq %rcx, (%rbp)
    leavew
    leaq 130(%rax), %rdx
    cmpq %rdx, %rsp
    jne fail
    movw $0x7788, %dx
    cmpq %rdx, %rbp
    jne fail
#else
    movq $0x1357, -8(%rbp)
    movq $0x2468, -16(%rbp)
    stc
    pushfq
    popq %r8
    enterq $16, $0xe3
    pushfq
    popq %r9
    cmpq %r8, %r9
    jne fail
    leaq -48(%rax), %rdx
    cmpq %rdx, %rsp
    jne fail
    leaq -8(%rax), %rdx
    cmpq %rdx, %rbp
    jne fail
    cmpq %rdx, -24(%rbp)
    jne fail
    cmpq $0x1357, -8(%rbp)
    jne fail
    cmpq $0x2468, -16(%rbp)
    jne fail
    leaveq
    cmpq %rsp, %rax
    jne fail
    leaq 128(%rax), %rdx
    cmpq %rdx, %rbp
    jne fail
    movw $0x4321, -2(%rbp)
    enterw $20, $2
    leaq -26(%rax), %rcx
    cmpq %rcx, %rsp
    jne fail
    leaq -2(%rax), %rcx
    cmpq %rcx, %rbp
    jne fail
    cmpw $0x4321, -2(%rbp)
    jne fail
    cmpw %bp, -4(%rbp)
    jne fail
    cmpw %dx, (%rbp)
    jne fail
    leavew
    cmpq %rbp, %rdx
    jne fail
    cmpq %rsp, %rax
    jne fail
    enterq $32, $0
    leaq -40(%rax), %rcx
    cmpq %rcx, %rsp
    jne fail
    leaveq
    cmpq %rbp, %rdx
    jne fail
    cmpq %rsp, %rax
    jne fail
#endif
    movl $0xf216c8c9, %eax
    jmp done
fail:
    movl $1, %eax
done:
    movq %r10, %rbp
    movq %r11, %rsp
    ret

.bss
.balign 16
arena:
    .space 131072
