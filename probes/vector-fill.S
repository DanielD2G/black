#ifndef STRIDE
#define STRIDE 16
#endif
#ifndef COUNT
#define COUNT 6
#endif
#if defined(MAIN)
.data
.balign 16
buffers:
    .space 32768
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq buffers(%rip),%r14
#else
    xorl %ecx,%ecx
    movl $32768,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#endif
    movl $850000,%ecx
    movl $0x31e9,%edi
    xorl %edx,%edx
    xorl %ebx,%ebx
1:
    addl $0x305,%edi
    movd %edi,%xmm6
    pshufd $0,%xmm6,%xmm6
#if !defined(INDEXED)
    leaq (%r14,%rdx),%r12
#endif
    .set offset,0
    .rept COUNT
#if defined(INDEXED)
    movdqu %xmm6,offset(%r14,%rdx)
#else
    movdqa %xmm6,offset(%r12)
#endif
    .set offset,offset+STRIDE
    .endr
    xorl 12(%r14,%rdx),%ebx
    addl 4+(COUNT-1)*STRIDE(%r14,%rdx),%ebx
    addl $560,%edx
    andl $16383,%edx
    decl %ecx
    jne 1b
    movl %ebx,%eax
    addq $40,%rsp
    ret
