// x87 and SSE code that round differently and take turns in hot loops, with a
// system call in between. 1/3 tells the four modes and three precisions apart.
#include <stdint.h>
#include <windows.h>

struct real { uint64_t mantissa; uint16_t exponent; };
static const double three = 3.0, one = 1.0;

static __attribute__((noinline)) int x87(uint16_t cw, double by, int turns, uint64_t want) {
    int bad = 0;
    __asm__ volatile("fldcw %0" : : "m"(cw));
    for (int i = 0; i < turns; i++) {
        struct real r;
        __asm__ volatile("fld1\n\tfdivl %1\n\tfstpt %0" : "=m"(r) : "m"(by));
        bad |= r.mantissa != want;
    }
    return bad;
}

static __attribute__((noinline)) int sse(uint32_t mxcsr, int turns, uint64_t want) {
    int bad = 0;
    __asm__ volatile("ldmxcsr %0" : : "m"(mxcsr));
    for (int i = 0; i < turns; i++) {
        union { double d; uint64_t bits; } r;
        __asm__ volatile("movsd %1, %%xmm0\n\tdivsd %2, %%xmm0\n\tmovsd %%xmm0, %0"
                         : "=m"(r) : "m"(one), "m"(three) : "xmm0");
        bad |= r.bits != want;
    }
    return bad;
}

// Both in one loop, which also changes the control word. xmm7 stays in its
// register all along.
static __attribute__((noinline)) int both(uint16_t cw, uint16_t other, int turns, uint64_t want,
                                          uint64_t single) {
    int bad = 0;
    for (int i = 0; i < turns; i++) {
        struct real r;
        union { double d; uint64_t bits; } s, t;
        __asm__ volatile(
            "movsd %4, %%xmm7\n\tfldcw %6\n\tfld1\n\tfdivl %5\n\tdivsd %5, %%xmm7\n\t"
            "fldcw %3\n\tfld1\n\tfdivl %5\n\tfstpt %0\n\tfstpl %2\n\tmovsd %%xmm7, %1"
            : "=m"(r), "=m"(s), "=m"(t) : "m"(cw), "m"(one), "m"(three), "m"(other) : "xmm7");
        bad |= r.mantissa != want || s.bits != single;
    }
    return bad;
}

uint32_t __stdcall entry(void) {
    static const uint16_t precision[] = {0x000, 0x200, 0x300};
    // Mantissas of 1/3 rounded down and up.
    static const uint64_t thirds[3][2] = {
        {0xaaaaaa0000000000, 0xaaaaab0000000000},
        {0xaaaaaaaaaaaaa800, 0xaaaaaaaaaaaab000},
        {0xaaaaaaaaaaaaaaaa, 0xaaaaaaaaaaaaaaab},
    };
    // Whether a positive third goes up in each mode, by precision.
    static const uint8_t up[3] = {5, 4, 5};
    uint32_t failed = 0;
    for (int round = 0; round < 6000; round++) {
        unsigned mode = round & 3, p = round / 4 % 3, other = round / 12 & 3;
        uint16_t cw = 0x3f | precision[p] | mode << 10;
        uint64_t want = thirds[p][up[p] >> mode & 1];
        uint64_t single = 0x3fd5555555555555 + (other == 2);
        int turns = 1 + (round & 31);
        if (x87(cw, three, turns, want)) failed |= 1;
        if (sse(0x1f80 | other << 13, turns, single)) failed |= 2;
        if (both(cw, 0x27f | other << 10, turns, want, single)) failed |= 4;
        SetLastError(round);
        // Down and up change places for a negative number.
        unsigned mirror = mode == 1 || mode == 2 ? mode ^ 3 : mode;
        if (x87(cw, -three, turns, thirds[p][up[p] >> mirror & 1])) failed |= 8;
        if (GetLastError() != (DWORD)round) failed |= 16;
        if (sse(0x1f80 | mode << 13, 2, 0x3fd5555555555555 + (mode == 2))) failed |= 32;
    }
    return failed ? failed : 0x33320004;
}
