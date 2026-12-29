#if defined(DOUBLE)
#define SIZE 8
#define LOAD movsd
#define MUL mulsd
#define ADD addsd
#define VALUE .double
#else
#define SIZE 4
#define LOAD movss
#define MUL mulss
#define ADD addss
#define VALUE .float
#endif
.data
.balign 16
samples:
    .rept 32
    VALUE 0.5, -0.375, 0.0625, 0.625, 0.25, 1.5, -0.5, 0.375
    .endr
gains: VALUE 0.75, 0.125
bias: VALUE 0.03125,-0.0625
.text
.globl entry
entry:
    leaq samples(%rip),%r10
    leaq gains(%rip),%r9
    movl $2000000,%ecx
    xorl %edx,%edx
    xorps %xmm6,%xmm6
    jmp 1f
1:
#if defined(REVERSE)
    LOAD SIZE(%r10,%rdx,SIZE),%xmm15
    LOAD (%r10,%rdx,SIZE),%xmm8
#else
    LOAD (%r10,%rdx,SIZE),%xmm8
    LOAD SIZE(%r10,%rdx,SIZE),%xmm15
#endif
#if defined(POWER)
    MUL %xmm15,%xmm15
    MUL %xmm8,%xmm8
#else
    MUL SIZE(%r9),%xmm15
    MUL (%r9),%xmm8
    ADD 2*SIZE(%r9),%xmm8
    ADD 3*SIZE(%r9),%xmm15
#endif
    ADD %xmm15,%xmm8
    ADD %xmm8,%xmm6
    addl $6,%edx
    andl $255,%edx
    decl %ecx
    jne 1b
#if defined(DOUBLE)
    movq %xmm6,%rax
#else
    movd %xmm6,%eax
#endif
    ret
