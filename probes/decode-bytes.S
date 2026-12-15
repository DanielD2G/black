#ifndef SPARSE
.data
.balign 16
pages:
.space 32768
#endif
.text
.globl entry
entry:
    subq $40,%rsp
#ifdef SPARSE
    xorl %ecx,%ecx
    movl $32768,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r14
#else
    leaq pages(%rip),%r14
#endif
    movq %r14,%rdi
    movl $128,%ecx
    movabsq $0x0060403020100053,%rax
    rep stosq
    leaq 16384(%r14),%rdi
    movabsq $0xaf31ccf13833a4e9,%rax
    movl $64,%ecx
    rep stosq
    movl $4096,%r11d
    xorl %r8d,%r8d
1:
    leaq 16896(%r14),%rdi
    movq %r14,%rsi
    movl $128,%ecx
2:
    movzbl (%rsi),%eax
    movl %eax,%edx
    shrl $4,%eax
    andl $15,%edx
    cmp $14,%eax
    ja 9f
    movups 1(%rsi),%xmm2
    leaq 1(%rsi,%rax),%rsi
    movups %xmm2,(%rdi)
    addq %rax,%rdi
    movzwl (%rsi),%eax
    addq $2,%rsi
    cmp $32,%eax
    jb 9f
    movq %rdi,%r10
    subq %rax,%r10
    movups (%r10),%xmm1
    movups %xmm1,(%rdi)
    leaq 4(%rdi,%rdx),%rdi
    movl -4(%rdi),%ebx
    addl %ebx,%r8d
    decl %ecx
    jne 2b
    decl %r11d
    jne 1b
    movl %r8d,%eax
    addq $40,%rsp
    ret
9:
    movl $0xf001f001,%eax
    addq $40,%rsp
    ret
