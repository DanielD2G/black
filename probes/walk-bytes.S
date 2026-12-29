.text
.globl entry
entry:
    subq $40,%rsp
    xor %ecx,%ecx
    movl $1048576,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r15
    movq %r15,%rdi
    movl $131072,%ecx
    movabsq $0x1080eeb16407122a,%rax
    rep stosq
    xorl %edx,%edx
    movl $2000000,%ecx
    xorl %eax,%eax
1:
    movzbl (%r15,%rdx),%ebx
    addl %ebx,%eax
    addl $65541,%edx
    andl $1048575,%edx
    decl %ecx
    jnz 1b
    addl %edx,%eax
    addq $40,%rsp
    ret
