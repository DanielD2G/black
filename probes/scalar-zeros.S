#ifdef BLACK_DOUBLE
#define LOAD movsd
#define MUL mulsd
#define ADD addsd
#define SUB subsd
#define SIZE 8
#define VALUE .double
#else
#define LOAD movss
#define MUL mulss
#define ADD addss
#define SUB subss
#define SIZE 4
#define VALUE .float
#endif
.data
.balign 16
source:
    .rept 64
    VALUE 0.75,0.5,0.25,0.5
    .endr
.text
.globl entry
entry:
    leaq source(%rip),%rdx
    LOAD SIZE(%rdx),%xmm4
    LOAD 2*SIZE(%rdx),%xmm5
    xorps %xmm7,%xmm7
    xorl %eax,%eax
    movl $1966080,%ecx
    jmp 1f
1:
#ifdef BLACK_PACKED
    movups (%rdx,%rax,SIZE),%xmm0
#else
    LOAD (%rdx,%rax,SIZE),%xmm0
#endif
#ifdef BLACK_MEMORY
    MUL 2*SIZE(%rdx),%xmm0
    ADD SIZE(%rdx),%xmm0
#else
    MUL %xmm4,%xmm0
    ADD %xmm5,%xmm0
#endif
#if defined(BLACK_COPIES) || defined(BLACK_DOUBLE) || defined(BLACK_PACKED)
    movaps %xmm0,%xmm2
    MUL %xmm4,%xmm2
    SUB %xmm2,%xmm0
#endif
#ifdef BLACK_PAIR
    LOAD 2*SIZE(%rdx),%xmm3
    LOAD SIZE(%rdx),%xmm1
    MUL %xmm1,%xmm1
    MUL %xmm3,%xmm3
    ADD %xmm1,%xmm0
    ADD %xmm3,%xmm0
#endif
    ADD %xmm0,%xmm7
    incl %eax
    andl $127,%eax
    decl %ecx
    jne 1b
#ifdef BLACK_DOUBLE
    movq %xmm7,%rax
    shrq $32,%rax
#else
    movd %xmm7,%eax
#endif
    ret
