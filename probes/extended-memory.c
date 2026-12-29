#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
typedef void *(WINAPI *alloc_fn)(HANDLE, void *, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef void *(WINAPI *map_fn)(HANDLE, HANDLE, void *, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef LONG (WINAPI *nt_fn)(HANDLE, void **, SIZE_T *, ULONG, ULONG, void *, ULONG);
#define PROC(module, name) ((void *)GetProcAddress(GetModuleHandleW(module), name))

static int protections(void) {
    const DWORD flags = MEM_RESERVE | MEM_COMMIT;
    BYTE *p = VirtualAlloc(NULL, 8192, MEM_RESERVE, 4);
    HANDLE process = GetCurrentProcess();
    BYTE *top = VirtualAllocExNuma(process, NULL, 4096, flags | MEM_TOP_DOWN, 4, 0);
    CHECK(p && (uintptr_t)top > (uintptr_t)p);
    DWORD old;
    CHECK(VirtualProtectEx(process, top, 4096, 2, &old) && old == 4);
    CHECK(VirtualFreeEx(process, top, 0, MEM_RELEASE));
    CHECK(!VirtualAlloc(p, 1, MEM_RESET, 4) && GetLastError() == 487);
    CHECK(VirtualAlloc(p, 4096, MEM_COMMIT, 4) == p);
    p[3] = 47;
    CHECK(VirtualAlloc(p + 1, 1, MEM_RESET, 4) == p);
    CHECK(VirtualAlloc(p, 1, 0x1000000, 4) == p && p[3] == 47);
    MEMORY_BASIC_INFORMATION m;
    DWORD rights[] = {1, 2, 4, 0x10, 0x20, 0x40, 0x102, 0x104, 0x110, 0x120, 0x140,
                      0x202, 0x204, 0x440, 0x404, 0x40000010, 0x40000020, 0x40000040};
    DWORD previous = 4;
    for (unsigned i = 0; i < sizeof(rights)/sizeof(*rights); ++i) {
        CHECK(VirtualProtect(p, 1, rights[i], &old) && old == previous);
        CHECK(VirtualQuery(p, &m, sizeof(m)) && m.Protect == rights[i] && m.AllocationProtect == 4);
        previous = rights[i];
        BYTE *q = VirtualAlloc(NULL, 1, flags, previous);
        CHECK(q && VirtualQuery(q, &m, sizeof(m)) && m.Protect == previous && m.AllocationProtect == previous);
        CHECK(VirtualFree(q, 0, MEM_RELEASE));
    }
    DWORD bad[] = {0, 3, 8, 0x80, 0x101, 0x201, 0x401, 0x304, 0x604, 0x40000004, 0x804};
    for (unsigned i = 0; i < sizeof(bad)/sizeof(*bad); ++i) {
        CHECK(!VirtualProtect(p, 1, bad[i], &old) && GetLastError() == 87);
        CHECK(!VirtualAlloc(NULL, 1, flags, bad[i]) && GetLastError() == 87);
    }
    CHECK(!VirtualProtect(p, 0, 2, &old) && GetLastError() == 87);
    CHECK(!VirtualProtect(p, 1, 2, NULL) && GetLastError() == 998);
    CHECK(!VirtualProtect(p, 8192, 2, &old) && GetLastError() == 487);
    CHECK(VirtualProtect(p, 1, 4, &old) && old == previous && p[3] == 47);
    CHECK(!VirtualQuery(p, &m, sizeof(m)-1) && GetLastError() == 24);
    CHECK(!VirtualFree(p, 1, MEM_RELEASE) && GetLastError() == 87);
    CHECK(!VirtualFree(p + 4096, 0, MEM_RELEASE) && GetLastError() == 487);
    CHECK(!VirtualFree(p, 12288, MEM_DECOMMIT) && GetLastError() == 487);
    CHECK(!VirtualAlloc(p, 12288, MEM_COMMIT, 4) && GetLastError() == 487);
    CHECK(!VirtualAlloc(p, 1, flags, 4) && GetLastError() == 487);
    CHECK(!VirtualFree(p, 0, MEM_RELEASE | 2) && GetLastError() == 87);
    CHECK(!VirtualFree(p, 0, MEM_RELEASE | 1) && GetLastError() == 87);
    CHECK(VirtualFree(p, 0, MEM_RELEASE));
    CHECK(VirtualQuery(p, &m, sizeof(m)) && m.State == MEM_FREE && m.Protect == 1);
    CHECK(!VirtualAlloc(NULL, 0, flags, 4) && GetLastError() == 87);
    CHECK(!VirtualAlloc((void *)0x7fffffff0000ull, 1, flags, 4) && GetLastError() == 87);
    CHECK(!VirtualAlloc((void *)0x400000000000ull, 1, flags, 4) && GetLastError() == 487);
    CHECK(!VirtualAlloc(NULL, 1ull << 40, MEM_RESERVE, 4) && GetLastError() == 8);
    CHECK(!VirtualAlloc(NULL, 1, flags | MEM_WRITE_WATCH, 4) && GetLastError() == 87);
    CHECK(!VirtualAlloc(NULL, 1, 0x42000, 1) && GetLastError() == 87);
    CHECK(!VirtualAlloc(NULL, 1, 0x7000, 4) && GetLastError() == 87);
    CHECK(!PROC(L"kernel32.dll", "GetWriteWatch") && !PROC(L"kernel32.dll", "ResetWriteWatch"));
    CHECK(GetWriteWatch(0, NULL, 0, NULL, NULL, NULL) && ResetWriteWatch(NULL, 0));
    BYTE *image = (BYTE *)GetModuleHandleW(NULL);
    CHECK(!VirtualProtect(image, 1, 0x104, &old) && GetLastError() == 87);
    CHECK(VirtualProtect(image, 1, 8, &old));
    CHECK(VirtualQuery(image, &m, sizeof(m)) && m.Protect == 8);
    CHECK(VirtualProtect(image, 1, 0x80, &previous) && previous == 8);
    CHECK(VirtualProtect(image, 1, 1, &previous) && previous == 0x80);
    CHECK(VirtualProtect(image, 1, old, &previous) && previous == 1);
    return 0;
}

uint64_t entry(void) {
    int line = protections();
    if (line) return line;
    alloc_fn alloc = PROC(L"kernelbase.dll", "VirtualAlloc2");
    alloc_fn app = PROC(L"kernelbase.dll", "VirtualAlloc2FromApp");
    map_fn map = PROC(L"kernelbase.dll", "MapViewOfFile3");
    nt_fn nt = PROC(L"ntdll.dll", "NtAllocateVirtualMemoryEx");
    CHECK(alloc && app && map && nt);
    const DWORD flags = MEM_RESERVE | MEM_COMMIT;
    ULONG_PTR range[] = {0x30000000, 0x3fffffff, 0x20000};
    ULONG_PTR param[] = {1, (ULONG_PTR)range};
    CHECK(!app(NULL, NULL, 4096, flags, PAGE_EXECUTE_READWRITE, NULL, 0) && GetLastError() == ERROR_INVALID_PARAMETER);
    DWORD *memory = alloc(NULL, NULL, 4096, flags, PAGE_READWRITE, param, 1);
    CHECK((uintptr_t)memory >= range[0] && (uintptr_t)memory <= range[1] && !((uintptr_t)memory & 0x1ffff));
    *memory = 0x1234;
    WIN32_MEMORY_RANGE_ENTRY entry = {memory, 4096};
    CHECK(PrefetchVirtualMemory(GetCurrentProcess(), 1, &entry, 0) && *memory == 0x1234);
    CHECK(VirtualFree(memory, 0, MEM_RELEASE));
    range[2] = 123;
    CHECK(!alloc(NULL, NULL, 4096, flags, PAGE_READWRITE, param, 1) && GetLastError() == ERROR_INVALID_PARAMETER);
    void *base = NULL;
    SIZE_T bytes = 4097;
    SetLastError(123);
    CHECK(nt(NULL, &base, &bytes, flags, PAGE_READWRITE, NULL, 0) == (LONG)0xc0000008);
    CHECK(!nt(GetCurrentProcess(), &base, &bytes, flags, PAGE_READWRITE, NULL, 0));
    CHECK(base && bytes == 8192 && GetLastError() == 123 && VirtualFree(base, 0, MEM_RELEASE));
    MEMORYSTATUSEX status = {.dwLength = sizeof(status)};
    CHECK(GlobalMemoryStatusEx(&status));
    base = NULL;
    bytes = status.ullTotalPageFile + 4096;
    CHECK(nt(GetCurrentProcess(), &base, &bytes, flags, 4, NULL, 0) == (LONG)0xc000012d);
    CHECK(!base && bytes == status.ullTotalPageFile + 4096);
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 65536, NULL);
    CHECK(section);
    DWORD *a = map(section, NULL, NULL, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    DWORD *b = MapViewOfFile(section, FILE_MAP_READ, 0, 0, 0);
    CHECK(a && b);
    DWORD old;
    CHECK(!VirtualProtect(a, 1, 2, &old) && GetLastError() == 5);
    *a = 0x11223344;
    CHECK(*b == 0x11223344 && UnmapViewOfFile(a) && UnmapViewOfFile(b) && CloseHandle(section));
    CHECK(!GetLargePageMinimum());
    CHECK(!VirtualAlloc(NULL, 2 << 20, flags | MEM_LARGE_PAGES, PAGE_READWRITE) && GetLastError() == ERROR_PRIVILEGE_NOT_HELD);
    ULONG_PTR number = 1, page = 456;
    CHECK(!AllocateUserPhysicalPages(GetCurrentProcess(), &number, &page) && GetLastError() == ERROR_PRIVILEGE_NOT_HELD);
    CHECK(number == 1 && page == 456 && !MapUserPhysicalPages(NULL, 1, &page));
    CHECK(!FreeUserPhysicalPages(GetCurrentProcess(), &number, &page));
    return 0x4d454d32;
}
