// The first of the two calls that tell how much memory there is. Its sizes are as wide as a
// pointer, and for a program of 32 bits what does not fit is -1. One that is not made for
// large addresses is never told of more than 2 GB.
#define _WIN32_WINNT 0x0601
#include <stdint.h>
#include <windows.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

static uint64_t shown(uint64_t size) {
#ifdef LARGE
    return size > UINT32_MAX ? UINT32_MAX : size;
#else
    return sizeof(void *) == 4 && size > INT32_MAX ? INT32_MAX : size;
#endif
}

// What is free changes all the time.
static int about(uint64_t a, uint64_t b) {
    return (a > b ? a - b : b - a) <= b / 2;
}

// What the program uses is not free any more, also when it sees less RAM than there is.
static int used(void) {
    const SIZE_T size = (SIZE_T)512 << 20;
    MEMORYSTATUSEX now = {.dwLength = sizeof(now)};
    BYTE *p = VirtualAlloc(NULL, size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    CHECK(p);
    for (SIZE_T i = 0; i < size; i += 4096) p[i] = 1;
    CHECK(GlobalMemoryStatusEx(&now) && now.ullAvailPhys <= now.ullTotalPhys - size);
    CHECK(now.dwMemoryLoad >= (size >> 20) * 100 / (DWORD)(now.ullTotalPhys >> 20));
    CHECK(VirtualFree(p, 0, MEM_RELEASE));
    return 0;
}

// Programs that hide what they are write over their own header.
static int without_header(void) {
    MEMORYSTATUS before, after;
    BYTE *header = (BYTE *)GetModuleHandleW(NULL);
    DWORD old;
    GlobalMemoryStatus(&before);
    CHECK(VirtualProtect(header, 4096, PAGE_READWRITE, &old));
    for (int byte = 0; byte < 256; byte += 255) {
        for (int i = 0; i < 4096; i++) ((volatile BYTE *)header)[i] = byte;
        GlobalMemoryStatus(&after);
        CHECK(after.dwLength == sizeof(after) && after.dwTotalPhys == before.dwTotalPhys);
        CHECK(after.dwTotalPageFile == before.dwTotalPageFile && after.dwTotalVirtual == before.dwTotalVirtual);
    }
    return 0;
}

int WINAPI entry(void) {
    struct { MEMORYSTATUS now; DWORD after[2]; } s;
    for (unsigned i = 0; i < sizeof(s); i++) ((volatile BYTE *)&s)[i] = 0xa5;
    MEMORYSTATUSEX wide = {.dwLength = sizeof(wide)};
    CHECK(sizeof(MEMORYSTATUS) == 8 + 6 * sizeof(void *));
    CHECK(GlobalMemoryStatusEx(&wide));
    GlobalMemoryStatus(&s.now);
    CHECK(s.now.dwLength == sizeof(MEMORYSTATUS) && s.after[0] == 0xa5a5a5a5);
    CHECK(s.now.dwMemoryLoad <= 100);
    CHECK(s.now.dwTotalPhys == shown(wide.ullTotalPhys));
    CHECK(s.now.dwTotalPageFile == shown(wide.ullTotalPageFile));
    CHECK(s.now.dwTotalVirtual == shown(wide.ullTotalVirtual));
    CHECK(s.now.dwAvailPhys && about(s.now.dwAvailPhys, shown(wide.ullAvailPhys)));
    CHECK(about(s.now.dwAvailPageFile, shown(wide.ullAvailPageFile)));
    CHECK(about(s.now.dwAvailVirtual, shown(wide.ullAvailVirtual)));
    int line = used();
    if (!line) line = without_header();
    return line ? line : 0x4d535431;
}
