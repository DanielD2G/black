#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifdef ORACLE
#include <stdio.h>
#endif

enum { SAMPLES = 1024, BLOCKS = 1024 };

struct Filter {
    float fast[4], slow[4];
    uint32_t mask[4];
    float attack, decay, bias;
    float band[4], inverted[4];
};

static uint32_t bits(float x) {
    uint32_t word;
    memcpy(&word, &x, sizeof(word));
    return word;
}

#ifdef ORACLE
// Two one-pole filters in series. Each product rounds before the following subtraction.
static void filter(struct Filter *s, const float *in, float *out) {
    for (unsigned i = 0; i < SAMPLES; ++i) {
        volatile float delta = s->fast[0] - in[i];
        delta = delta + s->bias;
        delta = delta * s->attack;
        s->fast[0] -= delta;
        delta = s->slow[0] - s->fast[0];
        delta = delta * s->decay;
        s->slow[0] -= delta;
        out[i] = s->fast[0] - s->slow[0];
        s->bias = -s->bias;
    }
    // MOVAPS copies all lanes, while a memory MOVSS zeros the upper three before XORPS.
    s->band[0] = out[SAMPLES - 1];
    s->inverted[0] = s->bias;
    for (unsigned i = 1; i < 4; ++i) {
        s->band[i] = s->fast[i];
        memcpy(&s->inverted[i], &s->mask[i], 4);
    }
}
#else
_Static_assert(offsetof(struct Filter, attack) == 48 && offsetof(struct Filter, band) == 60,
               "unexpected filter layout");

static void filter(struct Filter *s, const float *in, float *out) {
    unsigned count = SAMPLES;
    uintptr_t distance = (uintptr_t)out - (uintptr_t)in;
    __asm__ volatile (
        "movups 0(%[s]), %%xmm0\n\t"
        "movups 16(%[s]), %%xmm1\n\t"
        "movups 32(%[s]), %%xmm5\n\t"
        "1:\n\t"
        "movaps %%xmm0, %%xmm4\n\t"
        "subss (%[p]), %%xmm4\n\t"
        "movss 56(%[s]), %%xmm2\n\t"
        "addss %%xmm2, %%xmm4\n\t"
        "movss 48(%[s]), %%xmm3\n\t"
        "mulss %%xmm4, %%xmm3\n\t"
        "subss %%xmm3, %%xmm0\n\t"
        "movaps %%xmm1, %%xmm4\n\t"
        "subss %%xmm0, %%xmm4\n\t"
        "mulss 52(%[s]), %%xmm4\n\t"
        "subss %%xmm4, %%xmm1\n\t"
        "movaps %%xmm0, %%xmm3\n\t"
        "subss %%xmm1, %%xmm3\n\t"
        "movss %%xmm3, (%[p],%[offset])\n\t"
        "xorps %%xmm5, %%xmm2\n\t"
        "movss %%xmm2, 56(%[s])\n\t"
        "addq $4, %[p]\n\t"
        "addl $-1, %[n]\n\t"
        "jne 1b\n\t"
        "movups %%xmm0, 0(%[s])\n\t"
        "movups %%xmm1, 16(%[s])\n\t"
        "movups %%xmm3, 60(%[s])\n\t"
        "movups %%xmm2, 76(%[s])"
        : [p] "+&r"(in), [n] "+&r"(count)
        : [s] "r"(s), [offset] "r"(distance)
        : "cc", "memory", "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5");
}
#endif

static float input[SAMPLES], output[SAMPLES + 2];
static struct Filter state = {
    .fast = {0.25f, 2, 3, 4}, .slow = {-0.125f, -5, -6, -7},
    .mask = {0x80000000, 0x3f400000, 0xbd000000, 0x41200000}, .bias = 0x1p-10f,
};

uint64_t entry(void) {
    uint32_t seed = 137, hash = 2166136261u;
    output[0] = 42;
    output[SAMPLES + 1] = -17;
    for (unsigned i = 0; i < SAMPLES; ++i) {
        seed = seed * 1664525u + 1013904223u;
        input[i] = ((int)(seed >> 16) - 32768) * 0x1p-15f;
    }
    for (unsigned block = 0; block < BLOCKS; ++block) {
        state.attack = (float)(29 + (block * 17 & 31)) * 0x1p-6f;
        state.decay = (float)(5 + (block * 7 & 15)) * 0x1p-7f;
        filter(&state, input, output + 1);
        if (output[0] != 42 || output[SAMPLES + 1] != -17)
            return 1;
        for (unsigned i = 1; i <= SAMPLES; ++i)
            hash = (hash ^ bits(output[i])) * 16777619u;
        const float *lanes[] = {state.fast, state.slow, state.band, state.inverted};
        for (unsigned i = 0; i < 4; ++i)
            for (unsigned j = 0; j < 4; ++j)
                hash = (hash ^ bits(lanes[i][j])) * 16777619u;
    }
    return hash;
}

#ifdef ORACLE
int main(void) {
    printf("0x%08x\n", (unsigned)entry());
    return 0;
}
#endif
