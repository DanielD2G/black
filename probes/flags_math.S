    .text
    .globl entry
entry:
    subq $40, %rsp
    movl $0x7fffffff, %edx
    addl $1, %edx
    movabsq $0x123456789abc7bef, %rax
    lahf
    movq %rax, %rcx
    movb $0x7b, %ah
    sahf
    lahf
    jno fail
    jnc fail
    jnz fail
    jp fail
    js fail
    movabsq $0x123456789abc96ef, %rdx
    cmpq %rdx, %rcx
    jne fail
    movabsq $0x123456789abc53ef, %rdx
    cmpq %rdx, %rax
    jne fail
    movl $1, %ecx
    movl $0x80000030, %edx
    clc
    .byte 0xd3, 0xf2
    pushfq
    popq %rax
    cmpl $0x60, %edx
    jne fail
    andl $0x8c5, %eax
    cmpl $0x805, %eax
    jne fail
    movl $32, %ecx
    stc
    .byte 0xd3, 0xf2
    cmc
    jc fail
    cmpl $0x60, %edx
    jne fail
    movabsq $0xaabbccddeeff00ff, %rax
    movabsq $0x1111222233334444, %rdx
    movl $2, %r9d
    mulb %r9b
    jno fail
    jnc fail
    movabsq $0xaabbccddeeff01fe, %rcx
    cmpq %rcx, %rax
    jne fail
    imulb %ah
    jo fail
    jc fail
    cmpw $-2, %ax
    jne fail
    movw $3, 32(%rsp)
    mulw 32(%rsp)
    jno fail
    jnc fail
    movabsq $0x1111222233330002, %rcx
    cmpq %rcx, %rdx
    jne fail
    cmpw $-6, %ax
    jne fail
    imulw %r9w
    jo fail
    jc fail
    movabsq $0x111122223333ffff, %rcx
    cmpq %rcx, %rdx
    jne fail
    movabsq $0xaabbccddeefffff4, %rcx
    cmpq %rcx, %rax
    jne fail
    movl $-3, %edx
    movsd value(%rip), %xmm0
    call *__imp_ldexp(%rip)
    movq %xmm0, %rax
    movabsq $0x3fc8000000000000, %rcx
    cmpq %rcx, %rax
    jne fail
    leaq 32(%rsp), %rdx
    movsd value(%rip), %xmm0
    call *__imp_frexp(%rip)
    cmpl $1, 32(%rsp)
    jne fail
    movq %xmm0, %rax
    movabsq $0x3fe8000000000000, %rcx
    cmpq %rcx, %rax
    jne fail
    leaq 32(%rsp), %rdx
    movsd value(%rip), %xmm0
    call *__imp_modf(%rip)
    movabsq $0x3ff0000000000000, %rcx
    cmpq %rcx, 32(%rsp)
    jne fail
    movq %xmm0, %rax
    movabsq $0x3fe0000000000000, %rcx
    cmpq %rcx, %rax
    jne fail
    movl $0x464d3634, %eax
    addq $40, %rsp
    ret
fail:
    movl $1, %eax
    addq $40, %rsp
    ret
    .section .rdata,"dr"
    .p2align 3
value:
    .double 1.5
