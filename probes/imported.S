.text
.globl entry
entry:
    subq $56,%rsp
    movq __imp_EncodePointer(%rip),%r12
    movq __imp_DecodePointer(%rip),%r13
    movl $70000,%ebx
    movl $54321,%edi
1:
    leal 13(%rdi,%rbx),%ecx
    call *%r12
    movq %rax,%rcx
    call *%r13
    movl %eax,%edi
    decl %ebx
    jne 1b
    movl %edi,%eax
    addq $56,%rsp
    ret
