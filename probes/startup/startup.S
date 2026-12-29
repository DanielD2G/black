.text
.globl DllMain
.globl steady
.globl startup
DllMain:
    movl $1,%eax
    ret
.macro prologue
    pushq %rsi
    pushq %rdi
    subq $56,%rsp
    movl $0x10b326d1,32(%rsp)
    xorl %eax,%eax
.endm
.macro init
    leaq 32(%rsp),%rsi
    leaq 36(%rsp),%rdi
    movl $4,%ecx
    rep movsb
    movl 36(%rsp),%ecx
    call update
    leaq 36(%rsp),%rdi
    movl $4,%ecx
    rep stosb
    addl 36(%rsp),%eax
.endm
.macro epilogue
    addq $56,%rsp
    popq %rdi
    popq %rsi
    ret
.endm
startup:
    prologue
    .rept 4096
    init
    .endr
    epilogue
steady:
    prologue
    movl $4096,%r9d
.Lloop:
    init
    decl %r9d
    jnz .Lloop
    epilogue
update:
    addl %ecx,%eax
    ret
