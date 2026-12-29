// Raise twice. First resume in the raising function, then unwind into entry.
.text
.globl entry
.seh_proc entry
entry:
    subq $56, %rsp
    .seh_stackalloc 56
    .seh_endprologue
    movl $1, %ecx
    leaq vector(%rip), %rdx
    call *__imp_AddVectoredExceptionHandler(%rip)
    movq %rax, token(%rip)
    call inner
    ud2
resume:
    cmpq $42, %rax
    jne fail
    cmpl $7, stage(%rip)
    jne fail
    addq $56, %rsp
    ret
    .seh_handler outer, @except, @unwind
.seh_endproc

.seh_proc inner
inner:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_endprologue
    movq $73, 32(%rsp)
    leaq 32(%rsp), %r9
    movl $1, %r8d
    xorl %edx, %edx
    movl $0x123, %ecx
    call *__imp_RaiseException(%rip)
    ud2
again:
    xorl %r9d, %r9d
    xorl %r8d, %r8d
    movl $1, %edx
    movl $0x456, %ecx
    call *__imp_RaiseException(%rip)
    ud2
    .seh_handler check, @except, @unwind
    .seh_handlerdata
    .long 0x1357
    .text
.seh_endproc

.seh_proc vector
vector:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_endprologue
    movq (%rcx), %rax
    cmpq $73, 32(%rax)
    jne fail
    incl stage(%rip)
    movq token(%rip), %rcx
    call *__imp_RemoveVectoredExceptionHandler(%rip)
    xorl %eax, %eax
    addq $40, %rsp
    ret
.seh_endproc

check:
    // The dispatcher's state must survive all four home slots.
    leaq 8(%rsp), %rax
    testb $15, %al
    jnz fail
    movq %rcx, 8(%rsp)
    movq %rdx, 16(%rsp)
    movq %r8, 24(%rsp)
    movq %r9, 32(%rsp)
    cmpq %rdx, 24(%r9)
    jne fail
    movq 16(%r9), %rax
    movl (%rax), %eax
    addq 8(%r9), %rax
    leaq inner(%rip), %r10
    cmpq %r10, %rax
    jne fail
    movq 56(%r9), %rax
    cmpl $0x1357, (%rax)
    jne fail
    incl stage(%rip)
    cmpl $0x123, (%rcx)
    jne second
    cmpl $2, stage(%rip)
    jne fail
    movq 16(%rcx), %rax
    cmpq %rax, 248(%r8)
    jne fail
    cmpq %rax, (%r9)
    jne fail
    leaq again(%rip), %rax
    movq %rax, 248(%r8)
    xorl %eax, %eax
    ret
second:
    cmpl $0x456, (%rcx)
    jne fail
    // Flag combinations here and in outer await confirmation on Windows.
    cmpl $1, 4(%rcx)
    je next
    cmpl $3, 4(%rcx)
    jne collided
    cmpl $0, 72(%r9)
    jne fail
    movl $7, 72(%r9)
    movl $3, %eax
    ret
collided:
    cmpl $0x43, 4(%rcx)
    jne fail
    cmpl $7, 72(%r9)
    jne fail
    cmpq %r8, 40(%r9)
    jne fail
    cmpq %rdx, 152(%r8)
    jne fail
    cmpq $42, 120(%r8)
    jne fail
next:
    movl $1, %eax
    ret

.seh_proc outer
outer:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_endprologue
    incl stage(%rip)
    cmpl $0x23, 4(%rcx)
    je done
    cmpl $4, stage(%rip)
    jne fail
    movq %rcx, %r8
    movq %rdx, %rcx
    leaq resume(%rip), %rdx
    movl $42, %r9d
    call *__imp_RtlUnwind(%rip)
fail:
    ud2
done:
    movl $1, %eax
    addq $40, %rsp
    ret
.seh_endproc

.bss
token: .quad 0
stage: .long 0
