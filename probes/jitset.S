#ifndef BLOCKS
#define BLOCKS 6144
#endif
#ifndef ROUNDS
#define ROUNDS 12
#endif
.text
.globl entry
entry:
    xorl %eax, %eax
    movl $ROUNDS, %ecx
1:
    .rept BLOCKS
    incl %eax
    testl %eax, %eax
    jz 2f
    .endr
    decl %ecx
    jnz 1b
2:
    ret
