#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
typedef void *(WINAPI *alloc_fn)(HANDLE, void *, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef void *(WINAPI *map_fn)(HANDLE, HANDLE, void *, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef LONG (WINAPI *nt_fn)(HANDLE, void **, SIZE_T *, ULONG, ULONG, void *, ULONG);
#define PROC(module, name) ((void *)GetProcAddress(GetModuleHandleW(module), name))

uint64_t entry(void) {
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
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 65536, NULL);
    CHECK(section);
    DWORD *a = map(section, NULL, NULL, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    DWORD *b = MapViewOfFile(section, FILE_MAP_READ, 0, 0, 0);
    CHECK(a && b);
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
