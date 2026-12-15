#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define ROOT "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts"

static int same(const WCHAR *wide, const char *ascii) {
    while (*ascii && *wide == *ascii) ++wide, ++ascii;
    return !*wide && !*ascii;
}

uint64_t entry(void) {
    HKEY root, key;
    WCHAR id[9], file[16], alias[5];
    char text[32];
    DWORD count, longest, n, type, seen = 0;
    CHECK(!RegOpenKeyExA(HKEY_LOCAL_MACHINE, ROOT, 0, KEY_READ, &root));
    CHECK(!RegQueryInfoKeyW(root, NULL, NULL, NULL, &count, &longest, NULL,
                           NULL, NULL, NULL, NULL, NULL));
    CHECK(count == 2 && longest == 8);
    for (DWORD i = 0; i < count; ++i) {
        n = 9;
        CHECK(!RegEnumKeyExW(root, i, id, &n, NULL, NULL, NULL, NULL) && n == 8 && !id[8]);
        int intl = same(id, "00020409");
        CHECK(intl || same(id, "00000409"));
        seen |= 1u << intl;
        CHECK(!RegOpenKeyW(root, id, &key));
        n = sizeof(file);
        CHECK(!RegGetValueW(key, NULL, L"Layout File", RRF_RT_REG_SZ, &type, file, &n));
        CHECK(type == REG_SZ && n == (intl ? sizeof(L"KBDUSX.DLL") : sizeof(L"KBDUS.DLL")));
        CHECK(same(file, intl ? "KBDUSX.DLL" : "KBDUS.DLL"));
        n = sizeof(text);
        CHECK(!RegQueryValueExA(key, "layout text", NULL, &type, (BYTE *)text, &n));
        const char *want = intl ? "United States-International" : "US";
        CHECK(type == REG_SZ && n == (intl ? sizeof("United States-International") : sizeof("US")));
        for (DWORD j = 0; j < n; ++j) CHECK(text[j] == want[j]);
        n = sizeof(alias);
        LONG status = RegGetValueW(key, NULL, L"Layout Id", RRF_RT_REG_SZ, NULL, alias, &n);
        if (intl) CHECK(!status && n == sizeof(alias) && same(alias, "0001"));
        else CHECK(status == ERROR_FILE_NOT_FOUND);
        CHECK(!RegCloseKey(key));
    }
    n = 9;
    CHECK(RegEnumKeyExW(root, count, id, &n, NULL, NULL, NULL, NULL) == ERROR_NO_MORE_ITEMS);
    CHECK(seen == 3 && !RegCloseKey(root));
    HKL us = GetKeyboardLayout(0), loaded[2];
    CHECK((uintptr_t)us == 0x04090409 && GetKeyboardLayoutList(0, NULL) == 1);
    CHECK(GetKeyboardLayoutList(2, loaded) == 1 && loaded[0] == us);
    HKL intl = LoadKeyboardLayoutW(L"00020409", 0);
    CHECK((uintptr_t)intl == 0xf0010409 && GetKeyboardLayout(0) == us);
    CHECK(GetKeyboardLayoutList(0, NULL) == 2 && GetKeyboardLayoutList(2, loaded) == 2);
    CHECK((loaded[0] == us && loaded[1] == intl) || (loaded[1] == us && loaded[0] == intl));
    return 0x4b5201;
}
