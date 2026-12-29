#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

uint64_t entry(void) {
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    const uintptr_t limit = (uintptr_t)si.lpMaximumApplicationAddress + 1;
    BYTE *base = (BYTE *)(uintptr_t)0x400000010000ULL;
    const SIZE_T size = 0x20000;
    const DWORD both = MEM_COMMIT | MEM_RESERVE;
    if ((uintptr_t)base >= limit) {
        if (VirtualAlloc(base, size, both, PAGE_READWRITE)) return 6;
        base = (BYTE *)(limit - 0x40000);
    }
    if (VirtualAlloc(base, size, MEM_RESERVE, PAGE_READWRITE) != base ||
        VirtualAlloc(base, size, MEM_COMMIT, PAGE_READWRITE) != base)
        return 1;
    volatile BYTE *p = base;
    p[0] = 17;
    p[size - 1] = 25;
    if (VirtualAlloc(base + 0x10000, size, both, PAGE_READWRITE) ||
        GetLastError() != ERROR_INVALID_ADDRESS || p[0] + p[size - 1] != 42)
        return 2;
    DWORD old;
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualProtect(base, size, PAGE_READONLY, &old) || old != PAGE_READWRITE ||
        VirtualQuery(base, &info, sizeof(info)) != sizeof(info) ||
        info.BaseAddress != base || info.AllocationBase != base || info.RegionSize != size ||
        VirtualQuery(base + size - 1, &info, sizeof(info)) != sizeof(info) ||
        info.BaseAddress != base + size - 4096 || info.AllocationBase != base || info.RegionSize != 4096 ||
        info.State != MEM_COMMIT || info.Protect != PAGE_READONLY || p[size - 1] != 25)
        return 3;
    if (!VirtualFree(base, 0, MEM_RELEASE) ||
        VirtualAlloc(base, size, both, PAGE_READWRITE) != base ||
        p[0] || p[size - 1] || !VirtualFree(base, 0, MEM_RELEASE))
        return 4;
    if (VirtualAlloc((void *)(uintptr_t)0x800000000000ULL, size, both, PAGE_READWRITE))
        return 5;
    return 0x48494748;
}
