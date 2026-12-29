.section .rdata,"dr"
bytes:
    .byte 0x80,0xff,0,1,2,0x7f,0xdb,0x41
bias:
    .long 37

.text
.globl entry
entry:
    movl $1000000, %ecx
    vpxor %ymm0, %ymm0, %ymm0
1:
    vpmovsxbd bytes(%rip), %ymm1
    vpmovzxbd bytes(%rip), %ymm2
    vpbroadcastd bias(%rip), %ymm3
    vpaddd %ymm1, %ymm1, %ymm1
    vpaddd %ymm3, %ymm2, %ymm2
    vpaddd %ymm2, %ymm1, %ymm1
    vpaddd %ymm1, %ymm0, %ymm0
    decl %ecx
    jnz 1b
    vextracti128 $1, %ymm0, %xmm1
    vpaddd %xmm1, %xmm0, %xmm0
    vpshufd $0x4e, %xmm0, %xmm1
    vpaddd %xmm1, %xmm0, %xmm0
    vpshufd $0xb1, %xmm0, %xmm1
    vpaddd %xmm1, %xmm0, %xmm0
    vmovd %xmm0, %eax
    vzeroupper
    ret
