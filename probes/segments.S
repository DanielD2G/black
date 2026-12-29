    .text
    .globl entry
entry:
    movq $-1, %rcx
    stc
    movl %fs, %ecx
    jnc fail
    cmpq $0x53, %rcx
    jne fail
    movq $-1, %rdx
    movw %cs, %dx
    cmpq $-65485, %rdx
    jne fail
    movq %gs, %rdx
    cmpq $0x2b, %rdx
    jne fail
    movl %ss, %eax
    cmpl %eax, %edx
    jne fail
    movl %ds, %eax
    cmpl %eax, %edx
    jne fail
    subq $8, %rsp
    movq $-1, (%rsp)
    movw %es, 1(%rsp)
    popq %rax
    cmpq $-16765953, %rax
    jne fail
    movq %gs:0x30, %r8
    movl $1000000, %ecx
.Lread:
    movq %gs:0x30, %rax
    movl %gs, %edx
    decl %ecx
    jnz .Lread
    cmpq %r8, %rax
    jne fail
    cmpl $0x2b, %edx
    jne fail
#ifndef GS_ONLY
    rdfsbase %r9
    rdgsbase %r10
    cmpq %r8, %r10
    jne fail
    movq %rsp, %r11
    pushw %fs
    popw %gs
    movl %gs, %edx
    cmpl $0x53, %edx
    jne restore_fail
    pushq %fs
    popq %fs
    cmpq %rsp, %r11
    jne restore_fail
    movl %ss, %edx
    movw %dx, %gs
    lslq %rdx, %rax
    jnz restore_fail
    movl $-1, %ecx
    cmpq %rcx, %rax
    jne restore_fail
    xorl %edx, %edx
    lslq %rdx, %rax
    jz restore_fail
    cmpq %rcx, %rax
    jne restore_fail
    wrgsbase %r8
    wrfsbase %r8
    movq %fs:0x30, %rax
    cmpq %r8, %rax
    jne restore_fail
    movq $-1, %rdx
    wrfsbase %edx
    rdfsbase %rax
    cmpq %rcx, %rax
    jne restore_fail
    wrfsbase %r9
    movl $1000000, %ecx
.Lbase:
    rdgsbase %rdx
    wrfsbase %rdx
    movq %fs:0x30, %rax
    decl %ecx
    jnz .Lbase
    wrfsbase %r9
    cmpq %r8, %rax
    jne restore_fail
    cmpq %gs:0x30, %r8
    jne restore_fail
#endif
    movl $0x534547, %eax
    ret
#ifndef GS_ONLY
restore_fail:
    movq %r11, %rsp
    movl %ss, %edx
    movw %dx, %gs
    wrgsbase %r8
    wrfsbase %r9
#endif
fail:
    xorl %eax, %eax
    ret
