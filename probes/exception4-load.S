#ifdef LIBRARY
// The second throw must reach the handler exported by the newly loaded DLL.
.text
.globl __CxxFrameHandler4
__CxxFrameHandler4:
    cmpl $0xe06d7363, (%rcx)
    jne wrong
    movl $42, %ecx
    jmp *__imp_ExitProcess(%rip)
wrong:
    movl $1, %eax
    ret
#else
.text
.globl entry
.seh_proc entry
entry:
    subq $40, %rsp
    .seh_stackalloc 40
    .seh_endprologue
    call trial
    cmpl $0x46483401, %eax
    jne done
    leaq library(%rip), %rcx
    call *__imp_LoadLibraryA(%rip)
    testq %rax, %rax
    jz done
    movl $0x4567, payload(%rip)
    call trial
    movl $7, %eax
done:
    addq $40, %rsp
    ret
.seh_endproc
.section .rdata,"dr"
library: .asciz "handlers\\vcruntime140_1.dll"
// A local wrapper leaves the unwind metadata unchanged when the IAT is rebound.
.text
wrapper:
    jmp __CxxFrameHandler4
#define __CxxFrameHandler4 wrapper
#define entry trial
#include "exception4.S"
#endif
