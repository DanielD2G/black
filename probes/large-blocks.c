// Blocks far larger than most programs ask for. Every allocator gives them while there is
// memory, says so when there is not, and then goes on as before.
#define _WIN32_WINNT 0x0601
#include <errno.h>
#include <malloc.h>
#include <objbase.h>
#include <psapi.h>
#include <stdint.h>
#include <stdlib.h>
#include <windows.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define LARGE ((SIZE_T)300 << 20)
#define SLACK ((SIZE_T)16 << 20)

// More than there can be. The compiler must not know it either.
#ifdef _WIN64
static volatile SIZE_T too_large = (SIZE_T)1 << 40;
#else
static volatile SIZE_T too_large = (SIZE_T)3 << 30;
#endif

static SIZE_T committed(void) {
    PROCESS_MEMORY_COUNTERS now;
    return GetProcessMemoryInfo(GetCurrentProcess(), &now, sizeof(now)) ? now.PagefileUsage : 0;
}

// Only the ends, since all of it would just take time.
static int works(volatile BYTE *p) {
    if (!p) return 0;
    p[0] = 1;
    p[LARGE - 1] = 2;
    return p[0] == 1 && p[LARGE - 1] == 2;
}

// Pages at the end of a block go back when it gets smaller. The rest stays where it is, so
// that works for the largest block there can be. Freeing it gives back everything.
static int shrink(HANDLE heap) {
#ifdef _WIN64
    MEMORYSTATUSEX now = {.dwLength = sizeof(now)};
    CHECK(GlobalMemoryStatusEx(&now));
    SIZE_T size = now.ullAvailPageFile / 4 * 3 & ~(SIZE_T)4095, step = size / 16 & ~(SIZE_T)4095;
#else
    SIZE_T size = (SIZE_T)1000 << 20, step = (SIZE_T)100 << 20;
#endif
    SIZE_T before = committed();
    BYTE *p = HeapAlloc(heap, 0, size);
    CHECK(p);
    p[0] = 7;
    p[size - step - 1] = 8;
    CHECK(HeapReAlloc(heap, 0, p, size - step) == p && HeapSize(heap, 0, p) == size - step);
    CHECK(p[0] == 7 && p[size - step - 1] == 8 && committed() < before + size - step + SLACK);
    CHECK(HeapReAlloc(heap, HEAP_REALLOC_IN_PLACE_ONLY, p, size / 2) == p && p[0] == 7);
    CHECK(HeapReAlloc(heap, HEAP_REALLOC_IN_PLACE_ONLY, p, size / 2 - 100) == p && p[0] == 7);
    CHECK(HeapFree(heap, 0, p) && committed() < before + SLACK);
    p = malloc(size);
    CHECK(p);
    p[0] = 7;
    CHECK(realloc(p, size - step) == p && p[0] == 7 && _msize(p) == size - step);
    free(p);
    CHECK(committed() < before + SLACK);
    // Smaller ones as well, and they may grow again where they are.
    for (int i = 0; i < 4; i++) {
        size = ((SIZE_T)64 - i) << 20;
        p = HeapAlloc(heap, 0, size);
        CHECK(p);
        p[100] = 9;
        CHECK(HeapReAlloc(heap, HEAP_REALLOC_IN_PLACE_ONLY, p, size - 4096) == p);
        CHECK(HeapReAlloc(heap, HEAP_REALLOC_IN_PLACE_ONLY | HEAP_ZERO_MEMORY, p, size) == p && !p[size - 1]);
        CHECK(HeapReAlloc(heap, HEAP_REALLOC_IN_PLACE_ONLY, p, size / 2) == p && p[100] == 9);
        CHECK(HeapFree(heap, 0, p) && committed() < before + SLACK);
    }
    return 0;
}

static int heap(HANDLE heap) {
    SIZE_T before = committed();
    BYTE *p = HeapAlloc(heap, HEAP_ZERO_MEMORY, LARGE);
    CHECK(p && !p[0] && !p[LARGE / 2] && !p[LARGE - 1]);
    CHECK(works(p) && HeapSize(heap, 0, p) == LARGE && committed() >= before + LARGE);
    CHECK(HeapFree(heap, 0, p) && committed() < before + SLACK);
    // A small one becomes a large one.
    p = HeapAlloc(heap, 0, 100);
    CHECK(p);
    p[99] = 9;
    p = HeapReAlloc(heap, HEAP_ZERO_MEMORY, p, LARGE);
    CHECK(p && p[99] == 9 && !p[100] && !p[LARGE - 1]);
    CHECK(!HeapReAlloc(heap, 0, p, too_large) && p[99] == 9 && HeapSize(heap, 0, p) == LARGE);
    CHECK(!HeapAlloc(heap, 0, too_large));
    CHECK(HeapFree(heap, 0, p) && committed() < before + SLACK && HeapValidate(heap, 0, NULL));
    return 0;
}

static int runtime(void) {
    SIZE_T before = committed();
    BYTE *p = malloc(LARGE);
    CHECK(works(p) && _msize(p) == LARGE && committed() >= before + LARGE);
    free(p);
    CHECK(committed() < before + SLACK);
    p = calloc(LARGE / 4, 4);
    CHECK(p && !p[0] && !p[LARGE - 1]);
    free(p);
    p = malloc(100);
    CHECK(p);
    p[99] = 9;
    p = realloc(p, LARGE);
    CHECK(p && p[99] == 9);
    errno = 0;
    CHECK(!realloc(p, too_large) && errno == ENOMEM && p[99] == 9 && _msize(p) == LARGE);
    p = realloc(p, 200);
    CHECK(p && p[99] == 9 && committed() < before + SLACK);
    free(p);
    p = _aligned_malloc(LARGE, 4096);
    CHECK(works(p) && !((uintptr_t)p & 4095));
    _aligned_free(p);
    CHECK(committed() < before + SLACK);
    errno = 0;
    CHECK(!malloc(too_large) && errno == ENOMEM);
    errno = 0;
    CHECK(!calloc(too_large / 16, 16) && errno == ENOMEM);
    errno = 0;
    CHECK(!_aligned_malloc(too_large, 64) && errno == ENOMEM);
    p = malloc(100);
    CHECK(p);
    free(p);
    return 0;
}

static int global(void) {
    HGLOBAL block = GlobalAlloc(GMEM_MOVEABLE, LARGE);
    CHECK(block && GlobalSize(block) == LARGE && works(GlobalLock(block)) && !GlobalUnlock(block));
    CHECK(!GlobalReAlloc(block, too_large, GMEM_MOVEABLE) && GetLastError() == ERROR_NOT_ENOUGH_MEMORY);
    CHECK(GlobalSize(block) == LARGE && !GlobalFree(block));
    block = GlobalAlloc(GMEM_FIXED, LARGE);
    CHECK(works(block) && !GlobalFree(block));
    SetLastError(0);
    CHECK(!GlobalAlloc(GMEM_FIXED, too_large) && GetLastError() == ERROR_NOT_ENOUGH_MEMORY);
    SetLastError(0);
    CHECK(!LocalAlloc(LMEM_MOVEABLE, too_large) && GetLastError() == ERROR_NOT_ENOUGH_MEMORY);
    return 0;
}

static int tasks(void) {
    BYTE *p = CoTaskMemAlloc(LARGE);
    CHECK(works(p));
    CHECK(!CoTaskMemRealloc(p, too_large) && p[0] == 1 && p[LARGE - 1] == 2);
    CoTaskMemFree(p);
    CHECK(!CoTaskMemAlloc(too_large));
    return 0;
}

int WINAPI entry(void) {
    int line = heap(GetProcessHeap());
    if (!line) line = shrink(GetProcessHeap());
    HANDLE own = HeapCreate(0, 0, 0);
    if (!line) line = own ? heap(own) : 1;
    if (!line) line = runtime();
    if (!line) line = global();
    if (!line) line = tasks();
    return line ? line : 0x4c424c4b;
}
