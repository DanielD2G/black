#include <stdint.h>
#include <windows.h>

__declspec(noreturn) void fail(void) {
    ExitProcess(1);
}

uint64_t entry(void) {
    LARGE_INTEGER freq;
    if (!QueryPerformanceFrequency(&freq) || freq.QuadPart <= 0) fail();
    uint32_t *pixels = VirtualAlloc(NULL, 65536, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!pixels) fail();
    uint32_t state = 42;
    for (uint32_t i = 0; i < 16384; ++i) {
        state = state * 1664525u + 1013904223u;
        pixels[i] = state ^ (state >> 12);
    }
    uint32_t sum = 0;
    for (uint32_t i = 0; i < 16384; ++i) sum += pixels[i];
    if (!VirtualFree(pixels, 0, MEM_RELEASE)) fail();
    return sum;
}
