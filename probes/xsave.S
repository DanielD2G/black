.text
.globl entry
entry:
    movq %rsp, %r11
    subq $960, %rsp
    andq $-64, %rsp
    vpxor %ymm0, %ymm0, %ymm0
    vmovdqa %ymm0, 512(%rsp)
    vmovdqa %ymm0, 544(%rsp)
    movq $0x12345678, 504(%rsp)
    movabsq $0x9800000000000000, %r8
    movq %r8, 832(%rsp)
    movw $0x4003, 840(%rsp)
    movw $0x077f, 842(%rsp)
    movl $0x3f80, 844(%rsp)
    fldcw 842(%rsp)
    fldt 832(%rsp)
    ldmxcsr 844(%rsp)
    vpcmpeqd %ymm15, %ymm15, %ymm15
    movl $7, %eax
    xorl %edx, %edx
    xsave64 (%rsp)
    cmpq $7, 512(%rsp)
    jne fail
    cmpq %r8, 32(%rsp)
    jne fail
    cmpq $-1, 400(%rsp)
    jne fail
    cmpq $-1, 824(%rsp)
    jne fail
    fninit
    vzeroall
    movl $0x5f80, 844(%rsp)
    ldmxcsr 844(%rsp)
    xrstor64 (%rsp)
    stmxcsr 844(%rsp)
    cmpl $0x3f80, 844(%rsp)
    jne fail
    fnstcw 842(%rsp)
    cmpw $0x077f, 842(%rsp)
    jne fail
    movq $0, 832(%rsp)
    fstpt 832(%rsp)
    cmpq %r8, 832(%rsp)
    jne fail
    vmovdqu %ymm15, 864(%rsp)
    cmpq $-1, 864(%rsp)
    jne fail
    cmpq $-1, 888(%rsp)
    jne fail
    movl $2, %eax
    vpxor %ymm15, %ymm15, %ymm15
    xsave (%rsp)
    cmpq $7, 512(%rsp)
    jne fail
    cmpq $0, 400(%rsp)
    jne fail
    cmpq $-1, 824(%rsp)
    jne fail
    movl $4, %eax
    xrstor (%rsp)
    vmovdqu %ymm15, 864(%rsp)
    cmpq $0, 864(%rsp)
    jne fail
    cmpq $-1, 888(%rsp)
    jne fail
    movq $3, 512(%rsp)
    xrstor (%rsp)
    vmovdqu %ymm15, 864(%rsp)
    cmpq $0, 888(%rsp)
    jne fail
    cmpq $0x12345678, 504(%rsp)
    jne fail
    movl $0x58534156, %eax
    jmp done
fail:
    xorl %eax, %eax
done:
    vzeroupper
    movq %r11, %rsp
    ret
