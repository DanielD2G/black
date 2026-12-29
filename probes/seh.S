// An exception that nobody takes. The padding leaves each return address at a
// place that the suite knows.
#define AT(function, offset, size) .org function + offset - size, 0x90

.text
.globl entry
.seh_proc entry
entry:
    pushq %rbx
    .seh_pushreg %rbx
    subq $32, %rsp
    .seh_stackalloc 32
    .seh_endprologue
    AT(entry, 0x20, 5)
    call middle
    movl $1, %eax
    addq $32, %rsp
    popq %rbx
    ret
.seh_endproc

// The frame of this one is found through its frame pointer.
.balign 256
.seh_proc middle
middle:
    pushq %rbp
    .seh_pushreg %rbp
    subq $64, %rsp
    .seh_stackalloc 64
    leaq 32(%rsp), %rbp
    .seh_setframe %rbp, 32
    .seh_endprologue
    subq $32, %rsp
#ifdef CALLBACK
    leaq once(%rip), %rcx
    leaq raise(%rip), %rdx
    xorl %r8d, %r8d
    xorl %r9d, %r9d
    AT(middle, 0x40, 6)
    call *__imp_InitOnceExecuteOnce(%rip)
#else
    AT(middle, 0x40, 5)
    call raise
#endif
    leaq 32(%rbp), %rsp
    popq %rbp
    ret
.seh_endproc

.balign 256
.seh_proc raise
raise:
    subq $72, %rsp
    .seh_stackalloc 72
    .seh_endprologue
#if defined(NULL_CALL)
    xorl %eax, %eax
    AT(raise, 0x60, 2)
    call *%rax
#else
#ifdef CALLBACK
    movq $0x11, 32(%rsp)
    movq $0x22, 40(%rsp)
    movl $2, %r8d
    xorl %edx, %edx
    movl $0xe0424c4b, %ecx
#else
    movq $0x19930520, 32(%rsp)
    leaq payload(%rip), %rax
    movq %rax, 40(%rsp)
    leaq throw_info(%rip), %rax
    movq %rax, 48(%rsp)
    leaq __ImageBase(%rip), %rax
    movq %rax, 56(%rsp)
    movl $4, %r8d
    movl $1, %edx
    movl $0xe06d7363, %ecx
#endif
    leaq 32(%rsp), %r9
    AT(raise, 0x60, 6)
    call *__imp_RaiseException(%rip)
#endif
    addq $72, %rsp
    ret
.seh_endproc

.data
.balign 8
once:
    .quad 0
// struct ProbeError : Tag, std::exception. The text belongs to the second base.
payload:
    .quad 0x4b42
    .quad 0
    .quad text
    .quad 0
text:
    .asciz "no device\n"
.balign 8
error_type:
    .quad 0, 0
    .asciz ".?AVProbeError@@"
.balign 8
exception_type:
    .quad 0, 0
    .asciz ".?AVexception@std@@"

.section .rdata,"dr"
.balign 4
throw_info:
    .long 0, 0, 0
    .rva catchable_types
catchable_types:
    .long 2
    .rva error, base
error:
    .long 0
    .rva error_type
    .long 0, -1, 0, 32, 0
base:
    .long 0
    .rva exception_type
    .long 8, -1, 0, 24, 0
