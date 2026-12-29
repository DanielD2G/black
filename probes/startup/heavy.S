#ifdef HEAVY_EXE
.section .rdata
dll:
    .asciz "Startup.dll"
symbol:
    .asciz "startup"
.text
.globl entry
entry:
    subq $40, %rsp
    leaq dll(%rip), %rcx
    call *__imp_LoadLibraryA(%rip)
    movq %rax, %rcx
    movl $1, %eax
    testq %rcx, %rcx
    jz .Ldone
    leaq symbol(%rip), %rdx
    call *__imp_GetProcAddress(%rip)
    testq %rax, %rax
    jz .Ldone
    call *%rax
    movl %eax, %eax
.Ldone:
    addq $40, %rsp
    ret
#else
.text
.globl DllMain
.globl startup
DllMain:
    movl $1, %eax
    ret
startup:
    subq $56, %rsp
    movl $1, %eax
    movl $5, 32(%rsp)
    movl $13, 36(%rsp)
    movl $17, 40(%rsp)
    .rept 141312
    movl 32(%rsp), %edx
    addl %eax, %edx
    movl %edx, 32(%rsp)
    movl 36(%rsp), %ecx
    addl %ecx, %edx
    movl %edx, 36(%rsp)
    movl 40(%rsp), %ecx
    addl %ecx, %edx
    movl %edx, 40(%rsp)
    xorl %edx, %eax
    orl $1, %eax
    jz .Lerror
    .endr
    addq $56, %rsp
    ret
.Lerror:
    xorl %eax, %eax
    addq $56, %rsp
    ret
#endif
