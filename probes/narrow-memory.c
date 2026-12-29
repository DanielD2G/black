// The address space of a 32-bit program ends where Windows says, and a walk
// over all of it ends there too.
#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

static uint32_t walk(HANDLE process, uint32_t end, uint32_t *largest) {
    MEMORY_BASIC_INFORMATION info;
    uint32_t at = 0;
    for (int steps = 0;; ++steps) {
        CHECK(steps < 100000);
        SIZE_T size = process ? VirtualQueryEx(process, (void *)at, &info, sizeof(info))
                              : VirtualQuery((void *)at, &info, sizeof(info));
        if (!size) break;
        CHECK(size == sizeof(info) && (uint32_t)info.BaseAddress == at);
        CHECK(info.RegionSize && !(info.RegionSize & 4095));
        CHECK(info.State == MEM_FREE || info.State == MEM_RESERVE || info.State == MEM_COMMIT);
        if (info.State == MEM_FREE && info.RegionSize > *largest) *largest = info.RegionSize;
        // It never goes back, nor past the end.
        CHECK(at + info.RegionSize > at && at + info.RegionSize <= end);
        at += info.RegionSize;
    }
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER && at == end);
    return 0;
}

uint64_t entry(void) {
    SYSTEM_INFO system;
    GetSystemInfo(&system);
    uint32_t end = (uint32_t)system.lpMaximumApplicationAddress + 1;
    CHECK(end >= 0x7fff0000 && !(end & 0xffff));
    uint32_t first = 0, second = 0, line;
    if ((line = walk(NULL, end, &first))) return line;
    char *block = VirtualAlloc(NULL, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    CHECK(block);
    if ((line = walk(GetCurrentProcess(), end, &second))) return line | 0x1000;
    CHECK(first > 1 << 20 && second <= first);
    CHECK(VirtualFree(block, 0, MEM_RELEASE));
    return 0x33320012;
}
