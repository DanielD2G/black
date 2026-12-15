#define _WIN32_WINNT 0x0601
#define PSAPI_VERSION 1
#include <windows.h>
#include <psapi.h>
#include <stdint.h>

__declspec(dllimport) DWORD WINAPI K32GetMappedFileNameA(HANDLE, LPVOID, LPSTR, DWORD);
__declspec(dllimport) DWORD WINAPI K32GetMappedFileNameW(HANDLE, LPVOID, LPWSTR, DWORD);

// A nonzero file offset must be aligned to 64 KiB, even in a standalone probe.
static const BYTE padding[65536 + 4097] __attribute__((used)) = {1};

static int same(const WCHAR *a, const WCHAR *b, DWORD n) {
    for (DWORD i = 0; i <= n; ++i)
        if (a[i] != b[i])
            return 0;
    return 1;
}

uint64_t entry(void) {
    HANDLE self = GetCurrentProcess();
    WCHAR path[MAX_PATH], image[MAX_PATH], view[MAX_PATH];
    char narrow[MAX_PATH];
    DWORD size = GetModuleFileNameW(NULL, path, MAX_PATH);
    if (size < 3 || size >= MAX_PATH || path[1] != L':')
        return 1;
    DWORD n = GetMappedFileNameW(self, (void *)entry, image, MAX_PATH);
    if (n <= size || n >= MAX_PATH || image[0] != L'\\' || image[n] ||
        !same(image + n - (size - 2), path + 2, size - 2))
        return 2;
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE)
        return 3;
    HANDLE section = CreateFileMappingW(file, NULL, PAGE_READONLY, 0, 0, L"map-name-section");
    if (!section || !CloseHandle(file))
        return 4;
    BYTE *whole = MapViewOfFile(section, FILE_MAP_READ, 0, 0, 0);
    BYTE *part = MapViewOfFileEx(section, FILE_MAP_READ, 0, 65536, 4097, NULL);
    if (!whole || !part || !CloseHandle(section))
        return 5;
    if (K32GetMappedFileNameW(self, part + 4096, view, MAX_PATH) != n || !same(view, image, n))
        return 6;
    if (GetMappedFileNameA(self, whole, narrow, MAX_PATH) != n || narrow[n])
        return 7;
    for (DWORD i = 0; i < n; ++i)
        if ((BYTE)narrow[i] != image[i])
            return 8;
    if (whole[0] != 'M' || whole[1] != 'Z' || whole[65536] != part[0])
        return 9;
    char tiny[2] = {1, 2};
    if (K32GetMappedFileNameA(self, part, tiny, 1) != 1 || tiny[0] || tiny[1] != 2)
        return 10;
    if (GetMappedFileNameA(NULL, whole, narrow, MAX_PATH) || GetLastError() != ERROR_INVALID_HANDLE)
        return 11;
    if (GetMappedFileNameA(self, whole, NULL, MAX_PATH) || GetLastError() != ERROR_INVALID_PARAMETER)
        return 12;
    if (GetMappedFileNameA(self, whole, narrow, 0) || GetLastError() != ERROR_INSUFFICIENT_BUFFER)
        return 13;
    if (K32GetMappedFileNameW(self, part + 8192, view, MAX_PATH) || GetLastError() != ERROR_UNEXP_NET_ERR)
        return 14;
    if (!UnmapViewOfFile(part) || GetMappedFileNameW(self, part, view, MAX_PATH) ||
        GetLastError() != ERROR_UNEXP_NET_ERR)
        return 15;
    BYTE *private_page = VirtualAlloc(part, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (private_page != part || K32GetMappedFileNameA(self, private_page, narrow, MAX_PATH) ||
        GetLastError() != ERROR_UNEXP_NET_ERR || !VirtualFree(private_page, 0, MEM_RELEASE))
        return 16;
    if (GetMappedFileNameW(self, whole + 65536, view, MAX_PATH) != n || !same(view, image, n))
        return 17;
    if (!UnmapViewOfFile(whole))
        return 18;
    return 0x4d415031;
}
