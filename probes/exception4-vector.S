// A vectored handler sees the throw before any cleanup or catch.
.text
.globl entry
.seh_proc entry
entry:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_endprologue
    movl $1, %ecx
    leaq observe(%rip), %rdx
    call *__imp_AddVectoredExceptionHandler(%rip)
    call trial
    cmpl $1, seen(%rip)
    je done
    movl $6, %eax
done:
    addq $40, %rsp
    ret
.seh_endproc

observe:
    movq (%rcx), %rax
    cmpl $0xe06d7363, (%rax)
    jne next
    cmpl $4, 24(%rax)
    jne next
    leaq payload(%rip), %rdx
    cmpq %rdx, 40(%rax)
    jne next
    cmpl $0x4567, (%rdx)
    jne next
    movq 8(%rcx), %rdx
    movq 16(%rax), %rax
    cmpq %rax, 248(%rdx)
    jne next
    incl seen(%rip)
next:
    xorl %r9d, %r9d
    xorl %eax, %eax
    ret
.data
seen: .long 0
#define entry trial
#include "exception4.S"
