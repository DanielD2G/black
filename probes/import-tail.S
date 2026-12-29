// An indirect call through a register dispatch thunk, as used by /guard:cf.
.text
.globl entry
.seh_proc entry
entry:
    pushq %rbx
    .seh_pushreg %rbx
    subq $48, %rsp
    .seh_stackalloc 48
    .seh_endprologue
    xorl %ecx, %ecx
    call *__imp_FlsAlloc(%rip)
    movl %eax, 32(%rsp)
    movl %eax, %ecx
    movl $42, %edx
    call *__imp_FlsSetValue(%rip)
#ifdef TIMED
    leaq start(%rip), %rcx
    call *__imp_QueryPerformanceCounter(%rip)
    movl $1048576, %ebx
#else
    movl $4096, %ebx
#endif
again:
    movl 32(%rsp), %ecx
    movq __imp_FlsGetValue(%rip), %rax
    call dispatch
    cmpq $42, %rax
    jne failed
    decl %ebx
    jne again
    leaq guest(%rip), %rax
    call dispatch
#ifdef TIMED
    cmpq $42, %rax
    jne failed
    leaq stop(%rip), %rcx
    call *__imp_QueryPerformanceCounter(%rip)
    movq stop(%rip), %rax
    subq start(%rip), %rax
#endif
    jmp done
failed:
    xorl %eax, %eax
done:
    addq $48, %rsp
    popq %rbx
    ret
.seh_endproc

dispatch:
    jmp *%rax
guest:
    movl $42, %eax
    ret

#ifdef TIMED
.data
start: .quad 0
stop: .quad 0
#endif
