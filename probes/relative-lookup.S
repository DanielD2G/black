.text
.globl entry
entry:
    subq $40, %rsp
#ifdef BLACK_SPARSE
    xorl %ecx, %ecx
    movl $4096, %edx
    movl $0x3000, %r8d
    movl $4, %r9d
    call *__imp_VirtualAlloc(%rip)
    testq %rax, %rax
    jz .Lfailed
    movdqu .Ltable(%rip), %xmm0
    movdqu %xmm0, (%rax)
    leaq .Ltable(%rip), %r11
    subq %r11, %rax
    shrq $2, %rax
    movq %rax, %r12
#endif
    movl $4194304, %ecx
    xorl %eax, %eax
    jmp .Lnext
#ifndef BLACK_SIGNED
.Lanchor:
#endif
.Lred:
    addl $19, %eax
    jmp .Ladvance
.Lgreen:
    addl $7, %eax
    jmp .Ladvance
.Lblue:
    addl $17, %eax
    jmp .Ladvance
.Lblack:
    addl $5, %eax
.Ladvance:
    decl %ecx
    jz .Ldone
.Lnext:
#ifdef BLACK_MIXED
    movl %ecx, %edx
    andl $15, %edx
    leaq .Lmap(%rip), %r10
    movzbl (%r10,%rdx), %edx
#else
    movl %ecx, %edx
#endif
#ifdef BLACK_FIXED
    andl $0, %edx
#else
    andl $3, %edx
#endif
#ifdef BLACK_SPARSE
    addq %r12, %rdx
#endif
    leaq .Lanchor(%rip), %r9
#ifdef BLACK_SIGNED
    movslq (%r9,%rdx,4), %rdx
#else
    movl .Ltable-.Lanchor(%r9,%rdx,4), %edx
#endif
#ifdef BLACK_CONTROL
    nop
#endif
    addq %r9, %rdx
    jmp *%rdx
.Lfailed:
    movl $-1, %eax
.Ldone:
    addq $40, %rsp
    ret
#ifndef BLACK_SIGNED
    .space 16384
#endif
    .balign 16
#ifdef BLACK_SIGNED
.Lanchor:
#endif
.Ltable:
    .long .Lred-.Lanchor, .Lgreen-.Lanchor, .Lblue-.Lanchor, .Lblack-.Lanchor
#ifdef BLACK_MIXED
.Lmap:
    .byte 0,1,1,3,2,2,0,3,0,1,3,3,2,0,1,2
#endif
