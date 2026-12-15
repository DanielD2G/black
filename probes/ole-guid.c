#include <windows.h>
#include <objbase.h>
#include <stdint.h>
#define TEST(expr) do { if (!(expr)) return __LINE__; } while (0)

static const GUID want = {0xfedcba98, 0xabcd, 0x1289, {0x8a, 0xb4, 0x5f, 0, 0x10, 0x23, 0xfe, 0x47}};
static const WCHAR upper[] = L"{FEDCBA98-ABCD-1289-8AB4-5F001023FE47}";
static const WCHAR mixed[] = L"{fEdCbA98-abcD-1289-8Ab4-5F001023fE47}";

static int same(const void *x, const void *y, UINT n) {
    const BYTE *a = x, *b = y;
    for (UINT i = 0; i < n; ++i)
        if (a[i] != b[i]) return 0;
    return 1;
}

uint64_t entry(void) {
    GUID id, zero = {0};
    WCHAR buf[40] = {0x1234}, *str = NULL;
    HKEY key;
    TEST(CLSIDFromString(mixed, &id) == S_OK && same(&id, &want, 16));
    TEST(StringFromGUID2(&id, buf, 38) == 0 && buf[0] == 0x1234);
    TEST(StringFromGUID2(&id, buf, -1) == 0 && buf[0] == 0x1234);
    buf[39] = 0x4567;
    TEST(StringFromGUID2(&id, buf, 39) == 39 && same(buf, upper, sizeof(upper)) && buf[39] == 0x4567);
    TEST(StringFromCLSID(&id, &str) == S_OK && same(str, upper, sizeof(upper)));
    CoTaskMemFree(str);
    TEST(IIDFromString(NULL, &id) == S_OK && same(&id, &zero, 16));
    TEST(IIDFromString(mixed, &id) == S_OK && same(&id, &want, 16));
    TEST(StringFromIID(&id, &str) == S_OK && same(str, upper, sizeof(upper)));
    CoTaskMemFree(str);
    TEST(IIDFromString(L"{broken}", &id) == E_INVALIDARG && same(&id, &want, 16));
    buf[0] = L'(';
    TEST(IIDFromString(buf, &id) == CO_E_IIDSTRING && same(&id, &want, 16));
    TEST(CLSIDFromString(buf, &id) == CO_E_CLASSSTRING && same(&id, &zero, 16));
    id = want;
    TEST(CLSIDFromString(L"{1fZ", &id) == CO_E_CLASSSTRING && id.Data1 == 31 && id.Data2 == want.Data2);
    TEST(CLSIDFromString(NULL, &id) == S_OK && same(&id, &zero, 16));
    TEST(CLSIDFromString(L"Black.TestClass", &id) == CO_E_CLASSSTRING);
    TEST(RegCreateKeyW(HKEY_CURRENT_USER, L"Software\\Classes\\Black.TestClass\\CLSID", &key) == ERROR_SUCCESS);
    TEST(RegSetValueExW(key, NULL, 0, REG_SZ, (const BYTE *)mixed, sizeof(mixed)) == ERROR_SUCCESS);
    TEST(RegCloseKey(key) == ERROR_SUCCESS);
    TEST(CLSIDFromString(L"BLACK.testClass", &id) == S_OK && same(&id, &want, 16));
    TEST(IIDFromString(L"Black.TestClass", &id) == E_INVALIDARG);
    return 0x617501;
}
