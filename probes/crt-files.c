#include <windows.h>
#include <direct.h>
#include <errno.h>
#include <io.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static int equal(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

uint64_t entry(void) {
    char drive[3], dir[256], stem[256], ext[256];
    _splitpath("D:\\game/saves.v1\\slot.1.dat", drive, dir, stem, ext);
    CHECK(equal(drive, "D:") && equal(dir, "\\game/saves.v1\\"));
    CHECK(equal(stem, "slot.1") && equal(ext, ".dat"));
    _splitpath(".cfg", NULL, NULL, stem, ext);
    CHECK(!stem[0] && equal(ext, ".cfg"));

    const wchar_t *folder = L"BlackCrt";
    const wchar_t *old = L"BlackCrt\\slot.tmp";
    const wchar_t *next = L"BlackCrt\\slot.dat";
    CHECK(!_wmkdir(folder));
    CHECK(_wmkdir(folder) == -1 && errno == EEXIST);
    HANDLE h = CreateFileW(old, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(h != INVALID_HANDLE_VALUE && CloseHandle(h));
    CHECK(_wrmdir(folder) == -1 && errno == ENOTEMPTY);
    CHECK(!_wrename(old, next));
    CHECK(_wunlink(old) == -1 && errno == ENOENT);
    CHECK(!_wunlink(next));
    CHECK(!_wrmdir(folder));
    return 0x63726673;
}
