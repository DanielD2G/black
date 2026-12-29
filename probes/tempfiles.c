#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static BOOL equal(const WCHAR *a, const WCHAR *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

static BOOL contains(const WCHAR *path, DWORD value) {
    DWORD read = 0, data = 0;
    HANDLE h = CreateFileW(path, GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) return FALSE;
    BOOL ok = ReadFile(h, &data, sizeof(data), &read, NULL);
    return CloseHandle(h) && ok && read == sizeof(data) && data == value;
}

uint64_t entry(void) {
    WCHAR name[MAX_PATH], temp[MAX_PATH];
    char other[MAX_PATH];
    ULARGE_INTEGER before, available, total, free;
    DWORD old = 0x12345678, replacement = 0xabcdef01, count;
    FILETIME stamp = {0x23456789, 0x01d98765}, actual;
    const WCHAR dir[] = L"BlackTemp";
    const WCHAR original[] = L"BlackTemp\\save";
    const WCHAR backup[] = L"BlackTemp\\previous";

    CHECK(GetDiskFreeSpaceExA(NULL, &before, &total, &free));
    CHECK(before.QuadPart == free.QuadPart && before.QuadPart <= total.QuadPart);
    CHECK(GetTempPathW(MAX_PATH, temp));
    CHECK(GetTempFileNameW(temp, NULL, 0, name));
    CHECK(DeleteFileW(name));
    CHECK(CreateDirectoryW(dir, NULL));
    CHECK(GetTempFileNameW(dir, L"Pref", 0x1000a, name) == 10);
    CHECK(equal(name, L"BlackTemp\\Prea.tmp"));
    CHECK(GetFileAttributesW(name) == INVALID_FILE_ATTRIBUTES);
    CHECK(GetTempFileNameW(dir, L"NEW", 0, name));
    CHECK(GetTempFileNameA("BlackTemp\\", "alt", 0, other));
    CHECK(!RemoveDirectoryA("BlackTemp") && GetLastError() == ERROR_DIR_NOT_EMPTY);
    HANDLE h = CreateFileW(original, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(h != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(h, &old, sizeof(old), &count, NULL) && count == sizeof(old));
    CHECK(CloseHandle(h));
    h = CreateFileW(name, GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    CHECK(h != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(h, &replacement, sizeof(replacement), &count, NULL) && count == sizeof(replacement));
    CHECK(SetFileTime(h, NULL, NULL, &stamp));
    CHECK(!ReplaceFileW(original, name, backup, 0, NULL, NULL));
    CHECK(GetLastError() == ERROR_SHARING_VIOLATION);
    CHECK(CloseHandle(h));
    CHECK(ReplaceFileW(original, name, backup, 0, NULL, NULL));
    CHECK(contains(original, replacement) && contains(backup, old));
    CHECK(GetFileAttributesW(name) == INVALID_FILE_ATTRIBUTES);
    h = CreateFileW(original, GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    CHECK(h != INVALID_HANDLE_VALUE && GetFileTime(h, NULL, NULL, &actual));
    CHECK(actual.dwLowDateTime == stamp.dwLowDateTime && actual.dwHighDateTime == stamp.dwHighDateTime);
    CHECK(!SetFileTime(h, NULL, NULL, &stamp) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(CloseHandle(h));
    CHECK(GetDiskFreeSpaceExW(dir, &available, NULL, &free));
    CHECK(available.QuadPart == free.QuadPart && available.QuadPart + 8 == before.QuadPart);
    CHECK(ReplaceFileA("BlackTemp\\save", other, NULL, 0, NULL, NULL));
    CHECK(GetFileAttributesA(other) == INVALID_FILE_ATTRIBUTES);
    CHECK(DeleteFileW(original) && DeleteFileW(backup));
    CHECK(RemoveDirectoryW(dir));
    CHECK(!GetDiskFreeSpaceExW(dir, &free, NULL, NULL));
    CHECK(GetDiskFreeSpaceExA("C:\\", NULL, NULL, &free) && free.QuadPart == before.QuadPart);
    return 0x66696c65;
}
