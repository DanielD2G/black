.data
    .balign 16
bounds:
    .quad 0,0,0,0
.text
.globl entry
entry:
    leaq bounds(%rip),%r10
    movl $2,%r11d
    movq $4194304,16(%r10)
    movl $0x7355ac36,%eax
    movl $0x80004000,%edx
    xorl %ecx,%ecx
    jmp 1f
1:
#ifdef BLACK_BODY
    xorl %ecx,%eax
    addl %edx,%eax
#endif
#ifdef BLACK_CARRY
    subl %edx,%eax
#endif
#ifndef BLACK_SINGLE
#ifdef BLACK_REPEAT
    incl %ecx
    decl %ecx
#else
    decq %rdx
#ifdef BLACK_CONTROL
    nop
#endif
    incl %eax
#endif
#ifdef BLACK_CONTROL
    nop
#endif
#endif
#if defined(BLACK_WIDE)
    incq %rcx
    cmpq 16(%r10),%rcx
#elif defined(BLACK_COUNTER)
    incl %ecx
    cmpl $4194304,%ecx
#elif defined(BLACK_CARRY)
    incl %ecx
    adcl $17,%edx
    cmpl $4194304,%ecx
#elif defined(BLACK_DEC)
    incl %ecx
    decl %eax
    andl 16(%r10),%eax
    cmpl $4194304,%ecx
#else
    incl %ecx
    cmpl (%r10,%r11,8),%ecx
#endif
    jb 1b
    xorl %edx,%eax
    addl %ecx,%eax
    ret
