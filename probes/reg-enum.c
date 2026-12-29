#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define CU HKEY_CURRENT_USER
#define ROOT "Software\\Black\\RegEnum"

static int same_time(FILETIME a, FILETIME b) {
    return a.dwLowDateTime == b.dwLowDateTime && a.dwHighDateTime == b.dwHighDateTime;
}

uint64_t entry(void) {
    HKEY root, key, child, sub, limited;
    DWORD n, cn, count, longest, max_class, values, max_name, max_bytes, security, disp;
    FILETIME stamp = {0}, copied = {0};
    char cls[12], name[64];
    WCHAR wname[64], wcls[16];
    CHECK(!RegCreateKeyExA(CU, ROOT, 0, "Parent", 0, KEY_ALL_ACCESS, NULL, &root, &disp));
    CHECK(disp == REG_CREATED_NEW_KEY);
    CHECK(!RegCreateKeyExW(root, L"Caf\x00e9", 0, L"Aud\x20ac", 0, KEY_ALL_ACCESS, NULL, &key, NULL));
    CHECK(!RegCreateKeyA(key, "Inner\\NotADirectChild", &sub) && !RegCloseKey(sub));
    CHECK(!RegCreateKeyExA(root, "CAF\xc9", 0, "Other", 0, KEY_READ, NULL, &child, &disp));
    CHECK(disp == REG_OPENED_EXISTING_KEY && !RegCloseKey(child));
    CHECK(!RegCreateKeyA(CU, ROOT "-Sibling", &sub) && !RegCloseKey(sub));
    CHECK(!RegSetValueExA(root, "LongName", 0, REG_SZ, (const BYTE *)"hello", 6));
    CHECK(!RegSetValueExW(root, NULL, 0, REG_DWORD, (const BYTE *)&disp, 4));
    cn = sizeof(cls);
    security = 99;
    CHECK(!RegQueryInfoKeyA(root, cls, &cn, NULL, &count, &longest, &max_class,
                           &values, &max_name, &max_bytes, &security, &stamp));
    CHECK(cn == 6 && cls[0] == 'P' && cls[5] == 't' && !cls[6]);
    CHECK(count == 1 && longest == 4 && max_class == 4);
    CHECK(values == 2 && max_name == 8 && max_bytes == 12 && !security && stamp.dwHighDateTime);
    CHECK(!RegQueryInfoKeyW(root, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, &copied));
    CHECK(same_time(stamp, copied));
    CHAR small[] = {'!', '!', '!', '!'};
    cn = 3;
    count = 99;
    CHECK(RegQueryInfoKeyA(root, small, &cn, NULL, &count, NULL, NULL, NULL, NULL, NULL, NULL, NULL) == ERROR_MORE_DATA);
    CHECK(cn == 2 && count == 1 && small[0] == 'P' && small[1] == 'a' && !small[2] && small[3] == '!');
    wcls[0] = 0x2255;
    cn = 6;
    CHECK(RegQueryInfoKeyW(root, wcls, &cn, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL) == ERROR_INSUFFICIENT_BUFFER);
    CHECK(cn == 6 && wcls[0] == 0x2255);
    cn = 0;
    CHECK(!RegQueryInfoKeyW(root, wcls, &cn, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL));
    CHECK(cn == 6 && wcls[0] == 0x2255);
    CHECK(RegQueryInfoKeyA(root, cls, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL) == ERROR_INVALID_PARAMETER);
    CHECK(!RegQueryInfoKeyW(key, NULL, NULL, NULL, &count, &longest, NULL, NULL, NULL, NULL, NULL, &stamp));
    CHECK(count == 1 && longest == 5);
    n = 4;
    cn = 5;
    wname[0] = 7;
    CHECK(RegEnumKeyExW(root, 0, wname, &n, NULL, wcls, &cn, &copied) == ERROR_MORE_DATA);
    CHECK(n == 4 && cn == 5 && wname[0] == 7 && wcls[0] == 0x2255 && same_time(stamp, copied));
    n = 5;
    cn = 4;
    CHECK(RegEnumKeyExW(root, 0, wname, &n, NULL, wcls, &cn, NULL) == ERROR_MORE_DATA);
    CHECK(n == 5 && cn == 4 && wname[0] == 7 && wcls[0] == 0x2255);
    cn = 5;
    CHECK(!RegEnumKeyExW(root, 0, wname, &n, NULL, wcls, &cn, NULL));
    CHECK(n == 4 && wname[0] == 'C' && wname[1] == 'a' && wname[3] == 0xe9 && !wname[4]);
    CHECK(cn == 4 && wcls[0] == 'A' && wcls[3] == 0x20ac && !wcls[4]);
    n = 5;
    cn = 5;
    CHECK(!RegEnumKeyExA(root, 0, name, &n, NULL, cls, &cn, &copied));
    CHECK(n == 4 && name[0] == 'C' && name[1] == 'a' && (BYTE)name[3] == 0xe9 && !name[4]);
    CHECK(cn == 4 && (BYTE)cls[3] == 0x80 && !cls[4] && same_time(stamp, copied));
    CHECK(RegEnumKeyExA(root, 1, name, &n, NULL, NULL, NULL, NULL) == ERROR_NO_MORE_ITEMS);
    CHECK(RegEnumKeyExA(root, 0, name, &n, &count, NULL, NULL, NULL) == ERROR_INVALID_PARAMETER);
    CHECK(RegEnumKeyA(root, 0, name, 4) == ERROR_MORE_DATA);
    CHECK(!RegEnumKeyW(root, 0, wname, 5) && wname[3] == 0xe9);
    CHECK(!RegOpenKeyExA(CU, ROOT, 0, KEY_QUERY_VALUE, &limited));
    CHECK(RegEnumKeyA(limited, 0, name, 64) == ERROR_ACCESS_DENIED);
    CHECK(!RegCloseKey(limited));
    CHECK(!RegOpenKeyExA(CU, ROOT, 0, KEY_ENUMERATE_SUB_KEYS, &limited));
    CHECK(!RegEnumKeyA(limited, 0, name, 64));
    CHECK(RegQueryInfoKeyA(limited, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL) == ERROR_ACCESS_DENIED);
    CHECK(!RegCloseKey(limited) && !RegCloseKey(key));
    CHECK(RegEnumKeyA(key, 0, name, 64) == ERROR_INVALID_HANDLE);
    CHECK(!RegDeleteValueA(root, "LONGname"));
    CHECK(!RegQueryInfoKeyA(root, NULL, NULL, NULL, NULL, NULL, NULL, &values, &max_name, &max_bytes, NULL, NULL));
    CHECK(values == 1 && !max_name && max_bytes == 4);
    CHECK(!RegCloseKey(root));
    return 0x617601;
}
