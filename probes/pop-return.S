.text
.globl entry
entry:
#ifdef SPARSE
#define THREE
    movq %rsp, %r15
    subq $40, %rsp
    xorl %ecx, %ecx
    movl $4096, %edx
    movl $0x3000, %r8d
    movl $4, %r9d
    call *__imp_VirtualAlloc(%rip)
    leaq 2048(%rax), %rsp
#endif
    movl $850000, %r10d
    movl $123, %eax
    movl $17, %esi
    movl $31, %edi
    movl $7, %ebx
1:
    call callee
    leal (%rax,%rsi,2), %eax
    addl %ebx, %eax
    decl %r10d
    jne 1b
#ifdef SPARSE
    movq %r15, %rsp
#endif
    ret
callee:
    pushq %rsi
#if defined(TWO) || defined(THREE) || defined(BODY) || defined(REPEATED)
    pushq %rdi
#endif
#if defined(THREE) || defined(BODY) || defined(REPEATED)
    pushq %rbx
#endif
    subq $32, %rsp
    leal 33(%rax,%rax,4), %eax
#ifdef BODY
    movl %eax, 8(%rsp)
    xorl %edi, %eax
    imull $5, %eax
    testl $32, %eax
    je 2f
    addl 8(%rsp), %eax
    shrl $1, %eax
2:
    movl 8(%rsp), %esi
    addl %esi, %eax
#endif
    addq $32, %rsp
#if defined(THREE) || defined(BODY) || defined(REPEATED)
    popq %rbx
#endif
#if defined(REPEATED)
    popq %rbx
#elif defined(TWO) || defined(THREE) || defined(BODY)
    popq %rdi
#endif
    popq %rsi
#ifdef CONTROL
    nop
#endif
    ret
