#ifndef N
#define N 96
#endif
#if !defined(SPARSE)
.data
.balign 16
dataset:
.space 16384
#endif
.text
.globl entry
entry:
    subq $40, %rsp
#ifdef SPARSE
    xorl %ecx,%ecx
    movl $16384,%edx
    movl $0x3000,%r8d
    movl $4,%r9d
    call *__imp_VirtualAlloc(%rip)
    movq %rax,%r15
#else
    leaq dataset(%rip),%r15
#endif
    movl $16384,%ecx
    movq %r15,%rdi
    movb $0x61,%al
    rep stosb
    movq $8192,%r11
    addq $3875,%r15
    movb $0,N(%r15)
    movb $0,N(%r15,%r11)
    movl $(1600000 / N),%r9d
    xorl %eax,%eax
1:
    movq %r15,%rsi
    movq %r11,%r10
2:
    movzbl (%rsi,%r10),%ebx
    movzbl (%rsi),%edi
    subl %edi,%ebx
    jnz 3f
    incq %rsi
    testl %edi,%edi
    jne 2b
3:
    subq %r15,%rsi
    addl %esi,%eax
    xorl %ebx,%eax
    decl %r9d
    jne 1b
    addq $40,%rsp
    ret
