#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

typedef DWORD (WINAPI *read_code)(void);

static BOOL check_view(const void *address, SIZE_T size, DWORD protection) {
    MEMORY_BASIC_INFORMATION info;
    return VirtualQuery(address, &info, sizeof(info)) == sizeof(info) &&
           info.AllocationBase == address && info.RegionSize == size &&
           info.Protect == protection && info.AllocationProtect == protection &&
           info.State == MEM_COMMIT && info.Type == MEM_MAPPED;
}

__declspec(dllimport) BOOL WINAPI K32EnumProcessModules(HANDLE, HMODULE *, DWORD, LPDWORD);

static int mapped_image(void) {
    const BYTE *image = (const BYTE *)GetModuleHandleW(NULL);
    const IMAGE_DOS_HEADER *dos = (const IMAGE_DOS_HEADER *)image;
    if (!image || dos->e_magic != IMAGE_DOS_SIGNATURE) return 13;
    const IMAGE_NT_HEADERS64 *nt = (const IMAGE_NT_HEADERS64 *)(image + dos->e_lfanew);
    DWORD size = nt->OptionalHeader.SizeOfImage, entry = nt->OptionalHeader.AddressOfEntryPoint;
    if (nt->Signature != IMAGE_NT_SIGNATURE || nt->FileHeader.Machine != IMAGE_FILE_MACHINE_AMD64 ||
        nt->OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR64_MAGIC || !entry || entry >= size) return 14;
    HANDLE self = GetCurrentProcess();
    DWORD before, after;
    if (!K32EnumProcessModules(self, NULL, 0, &before) || !before) return 15;
    HANDLE h = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, size, NULL);
    if (!h) return 16;
    BYTE *rw = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0);
    if (!rw) return 17;
    for (DWORD i = 0; i < size; ++i) rw[i] = image[i];
    if (!UnmapViewOfFile(rw)) return 18;
    const BYTE *ro = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
    if (!ro || !CloseHandle(h) || !check_view(ro, size, PAGE_READONLY)) return 19;
    for (DWORD i = 0; i < size; ++i)
        if (ro[i] != image[i]) return 20;
    DWORD flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    MEMORY_BASIC_INFORMATION info;
    HMODULE module;
    if (VirtualQuery(image + entry, &info, sizeof(info)) != sizeof(info) || info.Type != MEM_IMAGE ||
        !GetModuleHandleExW(flags, (LPCWSTR)(image + entry), &module) || (const BYTE *)module != image)
        return 21;
    if (VirtualQuery(ro + entry, &info, sizeof(info)) != sizeof(info) || info.Type != MEM_MAPPED ||
        info.AllocationBase != ro || info.Protect != PAGE_READONLY ||
        GetModuleHandleExW(flags, (LPCWSTR)ro, &module) || GetLastError() != ERROR_MOD_NOT_FOUND ||
        GetModuleHandleExW(flags, (LPCWSTR)(ro + entry), &module) || GetLastError() != ERROR_MOD_NOT_FOUND)
        return 22;
    if (!K32EnumProcessModules(self, NULL, 0, &after) || before != after || !UnmapViewOfFile(ro))
        return 23;
    return 0;
}

uint64_t entry(void) {
    const WCHAR *name = L"map-pagefile";
    HANDLE h = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE | SEC_COMMIT,
                                   0, 65537, name);
    if (!h)
        return 1;
    HANDLE alias = OpenFileMappingA(FILE_MAP_READ, FALSE, "map-pagefile");
    if (!alias || MapViewOfFile(alias, FILE_MAP_WRITE, 0, 0, 0) ||
        GetLastError() != ERROR_ACCESS_DENIED)
        return 2;
    BYTE *rw = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, 0);
    const BYTE *ro = MapViewOfFileEx(alias, FILE_MAP_READ, 0, 65536, 0, NULL);
    if (!rw || !ro || !CloseHandle(alias) || !CloseHandle(h) ||
        !check_view(rw, 69632, PAGE_READWRITE) || !check_view(ro, 4096, PAGE_READONLY))
        return 3;
    const volatile uint64_t *word = (const volatile uint64_t *)(ro + 4088);
    if (*word)
        return 4;
    *(volatile uint64_t *)(rw + 65536 + 4088) = UINT64_C(0x1122334455667788);
    if (*word != UINT64_C(0x1122334455667788) || !FlushViewOfFile(ro, 0))
        return 5;
    alias = OpenFileMappingW(FILE_MAP_WRITE, FALSE, name);
    if (!alias || !UnmapViewOfFile(ro) || !UnmapViewOfFile(rw))
        return 6;
    BYTE *again = MapViewOfFileEx(alias, FILE_MAP_WRITE, 0, 65536, 1, rw);
    if (again != rw || *(volatile uint64_t *)(again + 4088) != UINT64_C(0x1122334455667788) ||
        !CloseHandle(alias) || !UnmapViewOfFile(again))
        return 7;
    if (OpenFileMappingW(FILE_MAP_READ, FALSE, name) || GetLastError() != ERROR_FILE_NOT_FOUND)
        return 8;

    h = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_EXECUTE_READWRITE, 0, 4096, NULL);
    if (!h)
        return 9;
    rw = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0);
    const BYTE *rx = MapViewOfFile(h, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, 0);
    if (!rw || !rx || !CloseHandle(h) || !check_view(rx, 4096, PAGE_EXECUTE_READ) ||
        *(volatile uint64_t *)rw)
        return 10;
    volatile BYTE *code = rw;
    code[0] = 0xb8;
    code[1] = 7;
    code[5] = 0xc3;
    read_code run = (read_code)rx;
    if (run() != 7)
        return 11;
    code[1] = 42;
    if (run() != 42 || !UnmapViewOfFile(rw) || run() != 42 || !UnmapViewOfFile(rx))
        return 12;
    int result = mapped_image();
    if (result) return result;
    return 0x50414745;
}
