#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(c) do { if (!(c)) return __LINE__; } while (0)
enum { COUNT = 512, SPAN = 65536, STRIDE = 2 * SPAN };

static BOOL region(uintptr_t addr, uintptr_t alloc, SIZE_T size, DWORD state, DWORD type) {
    MEMORY_BASIC_INFORMATION m;
    return VirtualQueryEx(GetCurrentProcess(), (void *)addr, &m, sizeof(m)) == sizeof(m) &&
           (uintptr_t)m.BaseAddress == addr && (uintptr_t)m.AllocationBase == alloc &&
           m.RegionSize == size && m.State == state && m.Type == type;
}

uint64_t entry(void) {
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    uintptr_t limit = (uintptr_t)si.lpMaximumApplicationAddress + 1;
    uintptr_t top = 0x400000010000ull, shared = 0x200000010000ull;
    if (top >= limit) {
        CHECK(!VirtualAlloc((void *)top, SPAN, MEM_RESERVE, PAGE_READWRITE));
        top = limit - 2 * COUNT * STRIDE;
        shared = top - 2 * SPAN;
    }
    CHECK(si.dwPageSize == 4096 && limit > top + COUNT * STRIDE);
    HMODULE main = GetModuleHandleW(NULL);
    CHECK(main);
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, SPAN, NULL);
    CHECK(section);
    void *mapped = MapViewOfFileEx(section, FILE_MAP_WRITE, 0, 0, SPAN, (void *)shared);
    CHECK((uintptr_t)mapped == shared && CloseHandle(section));
    *(volatile DWORD *)mapped = 0x4d415036;
    for (unsigned i = COUNT; i-- > 0;) {
        void *p = (void *)(top + i * STRIDE);
        CHECK(VirtualAlloc(p, SPAN, MEM_RESERVE, PAGE_READWRITE) == p);
    }
    void *page = (void *)(top + 4096);
    CHECK(VirtualAlloc(page, 4096, MEM_COMMIT, PAGE_READWRITE) == page);
    *(volatile DWORD *)page = 42;
    CHECK(region(shared, shared, SPAN, MEM_COMMIT, MEM_MAPPED));
    CHECK(region(top, top, 4096, MEM_RESERVE, MEM_PRIVATE));
    CHECK(region(top + 4096, top, 4096, MEM_COMMIT, MEM_PRIVATE));
    CHECK(region(top + 8192, top, SPAN - 8192, MEM_RESERVE, MEM_PRIVATE));
    CHECK(region(top + SPAN, 0, SPAN, MEM_FREE, 0));
    MEMORY_BASIC_INFORMATION m;
    for (unsigned pass = 0; pass < 4; ++pass) {
        uintptr_t addr = 0;
        unsigned count = 0, images = 0, views = 0, reservations = 0;
        while (addr < limit) {
            CHECK(++count < COUNT * 3);
            CHECK(VirtualQuery((void *)addr, &m, sizeof(m)) == sizeof(m));
            CHECK((uintptr_t)m.BaseAddress == addr && m.RegionSize &&
                  !(m.RegionSize & 4095) && m.RegionSize <= limit - addr);
            if (m.State == MEM_FREE) {
                CHECK(!m.AllocationBase && !m.Type);
            } else if (m.Type == MEM_IMAGE) {
                CHECK(m.AllocationBase == main);
                ++images;
            } else if (m.Type == MEM_MAPPED) {
                CHECK(addr == shared && m.RegionSize == SPAN);
                ++views;
            } else {
                CHECK(m.Type == MEM_PRIVATE);
                if (addr >= top) {
                    uintptr_t offset = addr - top;
                    CHECK(offset / STRIDE < COUNT && offset % STRIDE < SPAN);
                    CHECK((uintptr_t)m.AllocationBase == addr - offset % STRIDE);
                    if (!(offset % STRIDE)) ++reservations;
                } else {
                    CHECK((uintptr_t)m.AllocationBase >= (uintptr_t)main && addr < (uintptr_t)main + (1ull << 32));
                }
            }
            addr += m.RegionSize;
        }
        CHECK(images && views == 1 && reservations == COUNT);
    }
    CHECK(!VirtualQuery((void *)limit, &m, sizeof(m)) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(*(volatile DWORD *)page == 42);
    DWORD marker = *(volatile DWORD *)mapped;
    CHECK(UnmapViewOfFile(mapped));
    for (unsigned i = 0; i < COUNT; ++i)
        CHECK(VirtualFree((void *)(top + i * STRIDE), 0, MEM_RELEASE));
    CHECK(region(shared, 0, limit - shared, MEM_FREE, 0));
    return marker;
}
