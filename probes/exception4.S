.text
.globl entry
.seh_proc entry
entry:
    pushq %rbx
    .seh_pushreg %rbx
    subq $64, %rsp
    .seh_stackalloc 64
    movdqa %xmm6, 48(%rsp)
    .seh_savexmm %xmm6, 48
    .seh_endprologue
    movl $0x1234, %ebx
    movq %rbx, %xmm6
    punpcklqdq %xmm6, %xmm6
    movq $0, 32(%rsp)
try_start:
    movq $41, 40(%rsp)
guard_live:
#ifdef MIXED
    call through_fh3
#elif defined(REGISTERS)
    call clobber
#else
    call raise_error
#endif
    movl $1, %eax
    jmp finish
resume:
#ifdef REGISTERS
    pushfq
    popq caught_flags(%rip)
#endif
    movl $2, %eax
    cmpl $0x1234, %ebx
    jne finish
    movq %xmm6, %rax
    cmpq %rbx, %rax
    jne finish
    psrldq $8, %xmm6
    movq %xmm6, %rax
    cmpq %rbx, %rax
    jne finish
    movl $3, %eax
    cmpq $43, 40(%rsp)
    jne finish
    movl $4, %eax
    leaq payload(%rip), %rcx
#ifdef BY_VALUE
    cmpl $0x4568, 32(%rsp)
    jne finish
    movl $5, %eax
    cmpl $0x4567, (%rcx)
#else
    cmpq %rcx, 32(%rsp)
    jne finish
    movl $5, %eax
    cmpl $0x4569, (%rcx)
#endif
    jne finish
    movl $0x46483401, %eax
finish:
    movdqa 48(%rsp), %xmm6
    addq $64, %rsp
    popq %rbx
    ret
    .seh_handler __CxxFrameHandler4, @unwind, @except
    .seh_handlerdata
    .rva function_info
    .text
.seh_endproc

.globl raise_error
.seh_proc raise_error
raise_error:
    pushq %rbx
    .seh_pushreg %rbx
    subq $80, %rsp
    .seh_stackalloc 80
    movdqa %xmm6, 64(%rsp)
    .seh_savexmm %xmm6, 64
    .seh_endprologue
    movl $0xdead, %ebx
    pxor %xmm6, %xmm6
    movq $0x19930520, 32(%rsp)
    leaq payload(%rip), %rax
    movq %rax, 40(%rsp)
    leaq throw_info(%rip), %rax
    movq %rax, 48(%rsp)
    leaq __ImageBase(%rip), %rax
    movq %rax, 56(%rsp)
    leaq 32(%rsp), %r9
    movl $4, %r8d
    movl $1, %edx
    movl $0xe06d7363, %ecx
    call *__imp_RaiseException(%rip)
    movdqa 64(%rsp), %xmm6
    addq $80, %rsp
    popq %rbx
    ret
.seh_endproc

destroy_exception:
    cmpl $0x4568, (%rcx)
    jne destroy_done
    incl (%rcx)
destroy_done:
    ret

destroy_guard:
    incq (%rcx)
    ret

catch_other:
    movq $-1, 40(%rdx)
    xorl %eax, %eax
    ret

#ifdef TERMINATE
.seh_proc catch_error
catch_error:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_endprologue
    call *__imp_terminate(%rip)
    int3
.seh_endproc
#else
catch_error:
#endif
    cmpq $42, 40(%rdx)
    jne catch_done
#ifdef BY_VALUE
    leaq 32(%rdx), %rax
    cmpl $0x4567, (%rax)
#else
    leaq payload(%rip), %rax
    cmpq %rax, 32(%rdx)
#endif
    jne catch_done
    incl (%rax)
    incq 40(%rdx)
catch_done:
#ifdef BAD_SELECTOR
    movl $1, %eax
#else
    xorl %eax, %eax
#endif
    ret

.data
.balign 8
error_type:
    .quad 0, 0
    .asciz ".?AVProbeError@@"
.balign 8
other_type:
    .quad 0, 0
    .asciz ".?AVOtherError@@"
.balign 4
payload:
    .long 0x4567

.section .rdata,"dr"
.balign 4
throw_info:
    .long 0
    .rva destroy_exception
    .long 0
    .rva catchable_types
catchable_types:
    .long 1
    .rva catchable
catchable:
    .long 0
    .rva error_type
    .long 0, -1, 0, 4, 0

// FH4 stores integers below 128 shifted left once. RVAs stay 32-bit.
#define SMALL(n) ((n) << 1)
function_info:
    .byte 0x38
    .rva unwind_map, try_map, ip_map
unwind_map:
    .byte SMALL(3)
state0:
    .byte SMALL(1 << 2)
state1:
    .byte SMALL(((state1 - state0) << 2) | 1)
    .rva destroy_guard
    .byte SMALL(40)
state2:
    .byte SMALL((state2 - state0 + 1) << 2)
try_map:
    .byte SMALL(1), SMALL(0), SMALL(1), SMALL(2)
    .rva handlers
handlers:
    .byte SMALL(2)
    .byte 0x17, SMALL(8)
    .rva other_type
    .byte SMALL(32)
    .rva catch_other
    .byte SMALL(resume - entry)
#ifdef BY_VALUE
    .byte 0x17, SMALL(0)
#else
    .byte 0x17, SMALL(8)
#endif
    .rva error_type
    .byte SMALL(32)
    .rva catch_error
    .byte SMALL(resume - entry)
ip_map:
    .byte SMALL(3)
    .byte SMALL(try_start - entry), SMALL(1)
    .byte SMALL(guard_live - try_start), SMALL(2)
    .byte SMALL(resume - guard_live), SMALL(0)
