#include <windows.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define GIB (1ull << 30)

DWORD entry(void) {
    BYTE *pool[3];
    MEMORY_BASIC_INFORMATION m;
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    SIZE_T end = (SIZE_T)info.lpMaximumApplicationAddress + 1;
    for (int i = 0; i < 3; ++i) {
        SIZE_T len = (16 * GIB) << i;
        BYTE *p = pool[i] = VirtualAlloc(NULL, len, MEM_RESERVE, PAGE_READWRITE);
        CHECK(p && (SIZE_T)p + len <= end);
        BYTE *last = p + len - 4096;
        CHECK(VirtualAlloc(p, 4096, MEM_COMMIT, 4) == p);
        CHECK(VirtualAlloc(last, 4096, MEM_COMMIT, 4) == last);
        p[0] = 10 + i;
        last[0] = 20 + i;
        CHECK(VirtualQuery(last, &m, sizeof(m)) && m.AllocationBase == p && m.RegionSize == 4096);
    }
    for (int i = 0; i < 3; ++i) {
        CHECK(pool[i][0] == 10 + i && pool[i][(16 * GIB << i) - 4096] == 20 + i);
        CHECK(VirtualFree(pool[i], 0, MEM_RELEASE));
    }
    CHECK(!VirtualQuery((void *)end, &m, sizeof(m)) && GetLastError() == 87);
    CHECK(!VirtualAlloc((void *)end, 4096, MEM_RESERVE, 4) && GetLastError() == 487);
    return 0x53504143;
}
