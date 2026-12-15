#if defined(MAIN)
.data
.balign 16
region: .space 16384
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#if defined(MAIN)
    leaq region(%rip),%r14
#else
    xorl %ecx,%ecx
    movl $16384,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#endif
    leaq 128(%r14),%r12
#if defined(SPLIT)
    xorl %ecx,%ecx
    movl $4096,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r13
#else
    leaq 4096(%r14),%r13
#endif
    movl $127,8(%r13)
    movl $19,-16(%r12)
    movl $77,%ebx
    xorl %edx,%edx
    movl $1500000,%ecx
    jmp 1f
1:
    movl -16(%r12),%eax
    decl %eax
    andl 8(%r13),%eax
    movl %eax,-16(%r12)
    addl %eax,%edx
    decl %ecx
    jne 1b
    movl %edx,%eax
    addq $40,%rsp
    ret
