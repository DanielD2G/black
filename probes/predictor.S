.text
.globl entry
entry:
    movl $1800000,%ecx
    movl $0x7459e421,%edi
    movl $0x56781234,%edx
    movl $0x9e3779b9,%ebx
    movl $1,%eax
1:
#if defined(BITS)
    movl %edi,%r8d
    shrl $5,%r8d
    andl $255,%r8d
    addl %r8d,%edx
    cmpl $9,%r8d
    jb 2f
    addl $7,%edx
2:
    movl %edx,%r9d
    shll $13,%r9d
    xorl %r9d,%edi
    sarl $8,%edx
    addl %ebx,%edx
#elif defined(CONDITIONS)
    addl %ebx,%edi
    shrl $3,%edi
    andl $127,%edi
    cmpl $33,%edi
    ja 2f
    subl $5,%edi
2:
    addl %edi,%ebx
    xorl %edi,%edx
    addl %edx,%eax
    leal 8(%rax),%r8d
    cmpl $37,%r8d
    jbe 3f
    xorl %eax,%ebx
3:
#else
    addq %rbx,%rdi
    subq $19,%rdx
    sarl $2,%edx
    leaq 32(%rdi,%rdi,4),%r8
    xorq %r8,%rbx
    subq $4,%rax
    shlq $3,%rax
    addq %rdx,%rax
#endif
    addl %edi,%eax
    subl $1,%ecx
    jne 1b
    xorl %edx,%eax
    addl %ebx,%eax
    ret
