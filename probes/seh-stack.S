// A dispatch frame must fit above the current thread's StackLimit.
.text
.globl entry
entry:
    subq $40, %rsp
    movl $1, %ecx
    leaq handler(%rip), %rdx
    call *__imp_AddVectoredExceptionHandler(%rip)
    movq %gs:16, %rsp
    addq $1024, %rsp
    int3
handler:
    movl $1, %ecx
    jmp *__imp_ExitProcess(%rip)
