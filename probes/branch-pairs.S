.text
.globl entry
entry:
    movl $3145728, %r8d
    xorl %edi, %edi
    movl $37, %eax
    movl $13, %edx
    jmp .Lbody
#ifdef BLACK_CONFLICT
    .balign 4096
#endif
.Lbody:
#if defined(BLACK_RANDOM) || defined(BLACK_QUARTER) || defined(BLACK_WIDE)
    imull $1664525, %edx, %edx
    addl $1013904223, %edx
#ifdef BLACK_QUARTER
    testl $0xc0000000, %edx
    je .Lright
#else
    testl %edx, %edx
    js .Lright
#endif
#elif defined(BLACK_FIXED)
    cmpl $13, %edx
    je .Lright
#elif defined(BLACK_RARE)
    testl $1023, %edi
    je .Lright
#elif defined(BLACK_SIGNED)
    decl %edx
    testl %edx, %edx
    jg .Lright
    movl $13, %edx
#else
    testl $1, %edi
    jne .Lright
#endif
    addl %edi, %eax
    jmp .Lend
#if defined(BLACK_CONFLICT)
    .balign 4096
#elif defined(BLACK_WIDE)
    .space 8192
#elif !defined(BLACK_SHORT) && !defined(BLACK_BACK)
    .space 256
#endif
.Lright:
    xorl %edi, %eax
#ifdef BLACK_BACK
    jmp .Lend
    .space 256
#endif
.Lend:
    incl %edi
    cmpl %r8d, %edi
    jb .Lbody
    xorl %edx, %eax
    ret
