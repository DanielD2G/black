#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shlwapi.h>

#define ROOT HKEY_CURRENT_USER
#define PATH "Software\\Black\\Fast"
#define READ_KEY KEY_QUERY_VALUE

static DWORD WINAPI create(void *arg) {
    (void)arg;
    HKEY h;
    if (RegCreateKeyW(ROOT, L"Software\\BLACK\\Fast", &h) ||
        RegSetValueExA(h, "item", 0, REG_BINARY, (const BYTE *)"ok", 2) ||
        RegCloseKey(h)) return 1;
    return 0;
}

static DWORD missing(void) {
    for (unsigned i = 0; i < 16384; ++i) {
        HKEY h = ROOT;
        if (RegOpenKeyExA(ROOT, PATH, 0, READ_KEY, &h) != ERROR_FILE_NOT_FOUND || h)
            return 1;
    }
    return 0;
}

DWORD entry(void) {
    if (missing()) return 1;
    HANDLE t = CreateThread(NULL, 0, create, NULL, 0, NULL);
    DWORD code;
    if (!t || WaitForSingleObject(t, INFINITE) || !GetExitCodeThread(t, &code) ||
        code || !CloseHandle(t)) return 2;
    char path[] = PATH;
    HKEY h, other;
    for (unsigned i = 0; i < 8192; ++i) {
        path[0] = (i & 1) ? 'S' : 's';
        if (RegOpenKeyExA(ROOT, path, 0, READ_KEY, &h) || !h ||
            RegOpenKeyExA(ROOT, path, 0, READ_KEY, &other) || !other || other == h)
            return 3;
        if (RegCloseKey(h)) return 4;
        if (i == 8191) break;
        if (RegCloseKey(other)) return 5;
    }
    BYTE data[2];
    DWORD n = 2;
    if (RegQueryValueExA(other, "item", NULL, NULL, data, &n) || n != 2 ||
        data[0] != 'o' || data[1] != 'k') return 6;
    if (RegSetValueExA(other, "item", 0, REG_BINARY, data, 2) != ERROR_ACCESS_DENIED)
        return 7;
    path[0] = 'X';
    h = ROOT;
    if (RegOpenKeyExA(ROOT, path, 0, READ_KEY, &h) != ERROR_FILE_NOT_FOUND || h)
        return 8;
    if (SHDeleteKeyA(ROOT, "software\\black") || RegCloseKey(other) != ERROR_INVALID_HANDLE)
        return 9;
    if (missing()) return 10;
    return 42;
}
