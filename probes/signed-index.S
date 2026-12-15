.text
.globl entry
entry:
    movl $3145728,%ecx
    xorl %r8d,%r8d
    movl $0x5a91,%r10d
    jmp .Lselect
#ifndef BLACK_NEGATIVE
.Lanchor:
#endif
.LcaseA:
    addl $2,%r8d
    jmp .Lnext
.LcaseB:
    addl $9,%r8d
    jmp .Lnext
.LcaseC:
    addl $16,%r8d
    jmp .Lnext
.LcaseD:
    addl $5,%r8d
.Lnext:
    decl %ecx
    jz .Ldone
.Lselect:
#if defined(BLACK_RANDOM)
    imull $1664525,%r10d,%r10d
    addl $1013904223,%r10d
    movl %r10d,%eax
    shrl $30,%eax
#elif defined(BLACK_FIXED)
    movl $2,%eax
#else
    movl %ecx,%eax
    andl $3,%eax
#endif
    subl $4,%eax
    leaq .Lanchor(%rip),%r9
#ifdef BLACK_EXTEND
    movslq %eax,%r11
#define INDEX %r11
#elif defined(BLACK_CONTROL)
    movslq %eax,%rax
    nop
#define INDEX %rax
#else
    cltq
#define INDEX %rax
#endif
#ifdef BLACK_NEGATIVE
    movslq .Lend-.Lanchor(%r9,INDEX,4),%rdx
#else
    movl .Lend-.Lanchor(%r9,INDEX,4),%edx
#endif
    addq %r9,%rdx
    jmp *%rdx
.Ldone:
    movl %r8d,%eax
    ret
#ifndef BLACK_SMALL
    .space 16384
#endif
    .balign 16
#ifdef BLACK_NEGATIVE
.Lanchor:
#endif
    .long .LcaseA-.Lanchor, .LcaseB-.Lanchor, .LcaseC-.Lanchor, .LcaseD-.Lanchor
.Lend:
