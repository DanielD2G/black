// The dispatcher builds these frames on the guest stack. The machine frame
// links a stack walk through the handler to the interrupted code.
.text
.globl search
.macro stub name, number, size
.balign 64
.seh_proc \name
\name:
    .seh_pushframe
    .seh_stackalloc \size
.if \number == 2
    // Saved nonvolatile registers in the target CONTEXT at rsp + 0x30.
    .seh_savereg %rbx, 0xc0
    .seh_savereg %rbp, 0xd0
    .seh_savereg %rsi, 0xd8
    .seh_savereg %rdi, 0xe0
    .seh_savereg %r12, 0x108
    .seh_savereg %r13, 0x110
    .seh_savereg %r14, 0x118
    .seh_savereg %r15, 0x120
    .irp n,6,7,8,9,10,11,12,13,14,15
    .seh_savexmm %xmm\n, 0x1d0 + 16 * \n
    .endr
.endif
    .seh_endprologue
    call *%rax
    movl $\number, %ecx
    movq $-0xa8, %r11
    jmp *%r11
.seh_endproc
.endm
stub search, 0, 0xc00
stub unwind, 1, 0x630
stub consolidate, 2, 0x500
