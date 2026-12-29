.section .rdata,"dr"
.balign 32
singles:
    .long 0x3f801000, 0xbf801000, 0x3f818000, 0x3f808000
    .long 0x00000001, 0x80000001, 0x7f7fffff, 0xff7fffff
halves:
    .short 0x3c00, 0xc000, 0x4000, 0xc200, 0x4200, 0xc400, 0x4400, 0xc500
    .short 0x4500, 0xc600, 0x4600, 0xc700, 0x4700, 0xc800, 0x4800, 0xc880
.text
.globl entry
entry:
    pushq %rdi
    subq $96, %rsp
    movl $0x5f80, (%rsp)
    ldmxcsr (%rsp)
    vmovups singles(%rip), %ymm0
    movl $100000, %ecx
1:
    vcvtps2ph $1, %ymm0, %xmm1
    decl %ecx
    jnz 1b
    vmovdqu %xmm1, (%rsp)
    cmpl $0xbc013c00, (%rsp)
    jne fail
    movabsq $0xfc007bff80010000, %rdx
    cmpq %rdx, 8(%rsp)
    jne fail
    vcvtps2ph $4, %ymm0, (%rsp)
    cmpl $0xbc003c01, (%rsp)
    jne fail
    cmpl $0x80000001, 8(%rsp)
    jne fail
    {vex} vcvtneps2bf16 %ymm0, %xmm1
    vmovdqu %xmm1, (%rsp)
    movabsq $0x3f803f82bf803f80, %rdx
    cmpq %rdx, (%rsp)
    jne fail
    movabsq $0xff807f8080000000, %rdx
    cmpq %rdx, 8(%rsp)
    jne fail
    vcvtneobf162ps (%rsp), %xmm1
    movd %xmm1, %eax
    cmpl $0xbf800000, %eax
    jne fail
    vbcstnebf162ps (%rsp), %ymm2
    vmovdqu %ymm2, 32(%rsp)
    cmpl $0x3f800000, 60(%rsp)
    jne fail
    vcvtneeph2ps halves(%rip), %ymm2
    vmovdqu %ymm2, 32(%rsp)
    cmpl $0x41000000, 60(%rsp)
    jne fail
    vbcstnesh2ps halves+2(%rip), %xmm1
    movntss %xmm1, 32(%rsp)
    movntsd %xmm1, 40(%rsp)
    sfence
    cmpl $0xc0000000, 32(%rsp)
    jne fail
    cmpl $0xc0000000, 44(%rsp)
    jne fail
    vpcmpeqd %ymm1, %ymm1, %ymm1
    vpslld $31, %ymm1, %ymm2
    vmovdqa %ymm2, %ymm3
    {vex} vpdpbusds %ymm1, %ymm1, %ymm3
    vmovdqu %ymm3, (%rsp)
    cmpl $0x80000000, 28(%rsp)
    jne fail
    {vex} vpdpbusd %ymm1, %ymm1, %ymm3
    vmovdqu %ymm3, (%rsp)
    cmpl $0x7ffffc04, 28(%rsp)
    jne fail
    vpsrlw $15, %ymm1, %ymm4
    vpsllw $15, %ymm4, %ymm4
    vpxor %ymm0, %ymm0, %ymm0
    {vex} vpdpwssds %ymm4, %ymm4, %ymm0
    movd %xmm0, %eax
    cmpl $0x7fffffff, %eax
    jne fail
    {vex} vpdpwssd %ymm4, %ymm4, %ymm0
    movd %xmm0, %eax
    cmpl $-1, %eax
    jne fail
    leaq 32(%rsp), %rdi
    movq $0, (%rdi)
    vmaskmovdqu %xmm2, %xmm1
    sfence
    movabsq $0xff000000ff000000, %rdx
    cmpq %rdx, (%rdi)
    jne fail
    movl $0x56454354, %eax
    jmp done
fail:
    xorl %eax, %eax
done:
    vzeroupper
    addq $96, %rsp
    popq %rdi
    ret
