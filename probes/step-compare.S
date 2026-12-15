.data
    .balign 16
bounds:
    .quad 0,0,0,0
.text
.globl entry
entry:
    subq $40,%rsp
#ifdef BLACK_SPARSE
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r10
#else
    leaq bounds(%rip),%r10
#endif
    movl $2,%r11d
    movq $4194304,16(%r10)
    movl $0x7f3f1531,%edx
#if defined(BLACK_DEC) || defined(BLACK_DEC64)
    movl $8388608,%eax
#else
    xorl %eax,%eax
#endif
    jmp 1f
1:
#ifdef BLACK_BODY
    addl %eax,%edx
    xorl $0x2134,%edx
#endif
#if defined(BLACK_DEC64)
    decq %rax
    cmpq 16(%r10),%rax
    ja 1b
#elif defined(BLACK_DEC)
    decl %eax
    cmpl (%r10,%r11,8),%eax
    ja 1b
#elif defined(BLACK_WIDE)
    incq %rax
    cmpq (%r10,%r11,8),%rax
    jb 1b
#else
    incl %eax
#ifdef BLACK_CONTROL
    nop
#endif
#ifdef BLACK_DIRECT
    cmpl 16(%r10),%eax
#else
    cmpl (%r10,%r11,8),%eax
#endif
#ifdef BLACK_SPLIT
    jae 2f
    jmp 1b
2:
#else
    jb 1b
#endif
#endif
    xorl %edx,%eax
    addq $40,%rsp
    ret
