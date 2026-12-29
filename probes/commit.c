// How much memory a program may commit. As on a PC with a page file that is more than the
// RAM, and what nobody has touched yet does not take any.
#define _WIN32_WINNT 0x0601
#include <stdint.h>
#include <windows.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define MIB ((uint64_t)1 << 20)

static MEMORYSTATUSEX status(void) {
    MEMORYSTATUSEX now = {.dwLength = sizeof(now)};
    if (!GlobalMemoryStatusEx(&now)) now.ullTotalPhys = 0;
    return now;
}

int entry(void) {
    MEMORYSTATUSEX before = status();
    CHECK(before.ullTotalPhys && before.ullAvailPhys <= before.ullTotalPhys);
    CHECK(before.ullTotalPageFile > before.ullTotalPhys);
    CHECK(before.ullAvailPageFile <= before.ullTotalPageFile);
#ifdef _WIN64
    SIZE_T size = before.ullTotalPhys + 512 * MIB;
    BYTE *p = VirtualAlloc(NULL, size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    CHECK(p);
    p[0] = 1;
    p[size - 1] = 2;
    MEMORYSTATUSEX now = status();
    uint64_t taken = before.ullAvailPageFile - now.ullAvailPageFile;
    CHECK(taken >= size && taken < size + 64 * MIB);
    CHECK(now.ullAvailPhys >= before.ullAvailPhys / 2);

    SIZE_T more = now.ullAvailPageFile + 64 * MIB;
    CHECK(!VirtualAlloc(NULL, more, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE));
    CHECK(GetLastError() == ERROR_COMMITMENT_LIMIT);
    SetLastError(0);
    CHECK(!CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, more >> 32, (DWORD)more, NULL));
    CHECK(GetLastError() == ERROR_COMMITMENT_LIMIT);
    CHECK(!HeapCreate(0, more, 0));
    // To reserve costs nothing, and a part of it can still be had.
    BYTE *q = VirtualAlloc(NULL, more, MEM_RESERVE, PAGE_READWRITE);
    CHECK(q);
    SetLastError(0);
    CHECK(!VirtualAlloc(q, more, MEM_COMMIT, PAGE_READWRITE) && GetLastError() == ERROR_COMMITMENT_LIMIT);
    CHECK(VirtualAlloc(q, 4096, MEM_COMMIT, PAGE_READWRITE) == q && !*q);
    CHECK(p[0] == 1 && p[size - 1] == 2);
    CHECK(VirtualFree(q, 0, MEM_RELEASE) && VirtualFree(p, 0, MEM_RELEASE));
    CHECK(status().ullAvailPageFile + 64 * MIB > before.ullAvailPageFile);
#endif
    return 0x434f4d54;
}
