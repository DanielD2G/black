.text
.globl entry
entry:
    subq $104, %rsp
    movq %rsp, %r11
    movl $2, %ecx
    movabsq $0x1111111122222222, %r8
    movq %r8, 8(%rsp)
    movq %r8, 16(%rsp)
    movq %r8, 24(%rsp)
    movq %r8, 32(%rsp)
    movabsq $0x7fffffff80000000, %rax
    movq %rax, 40(%rsp)
    movq %rax, 56(%rsp)
    notq %rax
    movq %rax, 48(%rsp)
    movq %rax, 64(%rsp)
    vmovdqu 40(%rsp), %ymm4
    movq $-1, 72(%rsp)
    movq $-1, 80(%rsp)
    movq $-1, 88(%rsp)
    movq $-1, 96(%rsp)
    movl $100000, %r9d
1:
    vmaskmovps (%r11,%rcx,4), %ymm4, %ymm0
    vmaskmovps %ymm0, %ymm4, 64(%r11,%rcx,4)
    decl %r9d
    jnz 1b
    movabsq $0xffffffff22222222, %rax
    cmpq %rax, 72(%rsp)
    jne fail
    cmpq %rax, 88(%rsp)
    jne fail
    movabsq $0x11111111ffffffff, %rax
    cmpq %rax, 80(%rsp)
    jne fail
    cmpq %rax, 96(%rsp)
    jne fail
    vmovdqu %ymm0, 72(%rsp)
    cmpq $0x22222222, 72(%rsp)
    jne fail
    movabsq $0x1111111100000000, %rax
    cmpq %rax, 96(%rsp)
    jne fail
    vmaskmovpd 8(%rsp), %xmm4, %xmm0
    vmovdqu %ymm0, 72(%rsp)
    cmpq $0, 72(%rsp)
    jne fail
    cmpq %r8, 80(%rsp)
    jne fail
    cmpq $0, 96(%rsp)
    jne fail
    vpmaskmovq %ymm0, %ymm4, 8(%rsp)
    cmpq %r8, 24(%rsp)
    jne fail
    cmpq $0, 32(%rsp)
    jne fail
    xorq %rax, %rax
    vpxor %xmm4, %xmm4, %xmm4
    vpmaskmovd (%rax), %xmm4, %xmm0
    vmaskmovpd %ymm0, %ymm4, (%rax)
    movl $0x4d41534b, %eax
    jmp done
fail:
    xorl %eax, %eax
done:
    vzeroupper
    addq $104, %rsp
    ret
