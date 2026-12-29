#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <malloc.h>
#include <stdint.h>

enum { BURST = 512, ROUNDS = 128 };
static BYTE *blocks[BURST];

static DWORD WINAPI consume(void *arg) {
    BYTE *p = arg;
    if (_aligned_msize(p, 64, 3) != 37 || p[36] != 91) return 10;
    p = _aligned_offset_recalloc(p, 5, 25, 128, 7);
    if (!p || (((uintptr_t)p + 7) & 127) || _aligned_msize(p, 128, 7) != 125 ||
        p[36] != 91 || p[37] || p[124]) return 11;
    p = _aligned_offset_realloc(p, 83, 64, 5);
    if (!p || (((uintptr_t)p + 5) & 63) || p[36] != 91) return 12;
    _aligned_free(p);
    for (unsigned i = 0; i < BURST; ++i) {
        p = blocks[i];
        if (_aligned_msize(p, 16, 0) != 24 || p[23] != (BYTE)i) return 13;
        _aligned_free(p);
    }
    return 0;
}

DWORD entry(void) {
    // Force the process allocator beyond its initial contiguous region.
    void *keep[14];
    for (unsigned i = 0; i < 14; ++i)
        if (!(keep[i] = malloc(768 * 1024))) return 1;
    for (unsigned i = 0; i < BURST; ++i) {
        blocks[i] = _aligned_malloc(24, 16);
        if (!blocks[i]) return 2;
        blocks[i][23] = (BYTE)i;
    }
    BYTE *p = _aligned_offset_malloc(37, 64, 3);
    if (!p || (((uintptr_t)p + 3) & 63)) return 3;
    p[36] = 91;
    HANDLE thread = CreateThread(NULL, 0, consume, p, 0, NULL);
    DWORD code;
    if (!thread || WaitForSingleObject(thread, INFINITE) ||
        !GetExitCodeThread(thread, &code) || !CloseHandle(thread)) return 4;
    if (code) return code;

    LARGE_INTEGER start, end;
    unsigned sum = 0;
    for (unsigned round = 0; round < ROUNDS + 8; ++round) {
        if (round == 8) QueryPerformanceCounter(&start);
        for (unsigned i = 0; i < BURST; ++i) {
            p = _aligned_malloc(24, 16);
            if (!p || ((uintptr_t)p & 15)) return 5;
            p[0] = (BYTE)round;
            p[23] = (BYTE)i;
            blocks[i] = p;
        }
        for (unsigned i = 0; i < BURST; ++i) {
            p = blocks[i];
            if (p[0] != (BYTE)round || p[23] != (BYTE)i) return 6;
            sum += p[23];
            _aligned_free(p);
        }
        p = _aligned_malloc(64, 16);
        if (!p) return 7;
        p[63] = (BYTE)round;
        p = _aligned_realloc(p, 4096, 128);
        if (!p || ((uintptr_t)p & 127) || p[63] != (BYTE)round ||
            _aligned_msize(p, 128, 0) != 4096) return 8;
        _aligned_free(p);
    }
    QueryPerformanceCounter(&end);
    uint64_t ticks = end.QuadPart - start.QuadPart;
    char text[] = "aligned 0000000000000000";
    for (unsigned i = 0; i < 16; ++i)
        text[8+i] = "0123456789abcdef"[(ticks >> (60-4*i)) & 15];
    OutputDebugStringA(text);
    for (unsigned i = 0; i < 14; ++i) free(keep[i]);
    if (sum != (ROUNDS + 8) * BURST * 255 / 2) return 9;
    return 0x414c474e;
}
