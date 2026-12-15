#include <stdint.h>
#include <windows.h>

#ifndef ITERATIONS
#define ITERATIONS 1
#endif

#define FRAME __attribute__((noinline, noclone))
static PVOID volatile expected[4];

// This leaf thunk has no unwind record and preserves the caller's Win64 home area.
extern WORD WINAPI capture(DWORD skip, DWORD count, PVOID *frames, PDWORD hash);
__asm__(".text\n"
        ".globl capture\n"
        "capture:\n"
        "movq (%rsp), %rax\n"
        "movq %rax, expected(%rip)\n"
        "jmp *__imp_RtlCaptureStackBackTrace(%rip)\n");

static FRAME DWORD inner(DWORD skip, DWORD count, BOOL with_hash) {
    expected[1] = __builtin_return_address(0);
    PVOID const guard = (PVOID)(uintptr_t)0xababababababababull;
    PVOID trace[10];
    for (UINT i = 0; i < 10; ++i)
        trace[i] = guard;
    struct { DWORD value, guard; } hash = {0x12345678, 0xfedcba98};
    WORD size = capture(skip, count, trace + 1, with_hash ? &hash.value : NULL);
    // Black starts the PE at entry, with no guest callers above it.
    if (size != (count < 4 - skip ? count : 4 - skip))
        return 1;
    if (trace[0] != guard || hash.guard != 0xfedcba98)
        return 2;
    DWORD sum = 0;
    for (UINT i = 0; i < size; ++i) {
        if (!trace[i + 1] || trace[i + 1] != expected[skip + i])
            return 3 + i;
        sum += (DWORD)(uintptr_t)trace[i + 1];
    }
    for (UINT i = size + 1; i < 10; ++i)
        if (trace[i] != guard)
            return 7;
    if (with_hash && size && hash.value != sum)
        return 8;
    return 0;
}

static FRAME DWORD middle(DWORD skip, DWORD count, BOOL with_hash) {
    expected[2] = __builtin_return_address(0);
    // Force a large stack allocation with executable-looking non-return addresses.
    PVOID volatile padding[40];
    padding[0] = padding[39] = (PVOID)inner;
    DWORD result = inner(skip, count, with_hash);
    return padding[0] == padding[39] ? result : 9;
}

static FRAME DWORD outer(DWORD skip, DWORD count, BOOL with_hash) {
    expected[3] = __builtin_return_address(0);
    return middle(skip, count, with_hash);
}

uint64_t entry(void) {
    static const struct { DWORD skip, count; BOOL hash; } cases[] = {
        {0, 4, TRUE}, {0, 1, TRUE}, {1, 2, TRUE}, {2, 2, FALSE},
        {3, 1, TRUE}, {1, 8, TRUE}, {4, 1, FALSE}, {0, 0, FALSE}};
    for (UINT trial = 0; trial < ITERATIONS; ++trial) {
        for (UINT i = 0; i < sizeof(cases) / sizeof(cases[0]); ++i) {
            DWORD error = outer(cases[i].skip, cases[i].count, cases[i].hash);
            if (error)
                return 0xe000 | (i << 4) | error;
        }
    }
    return 0x42545243;
}
