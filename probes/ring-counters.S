#if defined(MAIN)
.data
.balign 16
space:
    .space 16384
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq space(%rip),%r12
#else
    xorl %ecx,%ecx
    movl $16384,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r12
#endif
#if defined(SPLIT)
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#else
    leaq 128(%r12),%r14
#endif
    movl $255,12(%r14)
    movl $191,48(%r12)
    movl $0x3f420000,%eax
    movd %eax,%xmm3
    movl $0x40000000,%eax
    movd %eax,%xmm4
    pxor %xmm7,%xmm7
    movl $0xeee00000,%r11d
    movq $-1,%r9
    movl $940000,%ecx
    xorl %edx,%edx
    jmp 1f
1:
    movl 48(%r12),%ebx
    addl $19,%r11d
    decl %ebx
#if defined(SCALAR)
    movaps %xmm3,%xmm1
    mulss %xmm4,%xmm1
#endif
    incq %r9
    andl 12(%r14),%ebx
    movl %ebx,48(%r12)
#if defined(STREAM)
    leal (%r11,%rbx),%eax
    movl %eax,1024(%r12,%rbx,4)
    xorl 1024(%r12,%rbx,4),%edx
#elif defined(SCALAR)
    addss %xmm1,%xmm7
#endif
    addl %ebx,%edx
    decl %ecx
    jne 1b
    movd %xmm7,%eax
    xorl %r9d,%eax
    addl %edx,%eax
    xorl %r11d,%eax
    addq $40,%rsp
    ret
