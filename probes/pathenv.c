#include <windows.h>
#include <pathcch.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static int equal(const WCHAR *a, const WCHAR *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

uint64_t entry(void) {
    WCHAR path[64] = L"C:\\games\\temp\\file.bin";
    WCHAR env[32] = L"123456789";
    char narrow[12] = "012345678";
    const WCHAR *root = NULL;

    CHECK(GetDriveTypeW(NULL) == DRIVE_FIXED);
    CHECK(GetDriveTypeA("c:\\") == DRIVE_FIXED);
    CHECK(GetDriveTypeW(L"Z:\\") == DRIVE_NO_ROOT_DIR);
    CHECK(PathCchSkipRoot(path, &root) == S_OK && root == path + 3);
    CHECK(PathCchRemoveFileSpec(path, 64) == S_OK && equal(path, L"C:\\games\\temp"));
    CHECK(PathCchAppend(path, 64, L"\\..\\data") == S_OK && equal(path, L"C:\\games\\data"));
    CHECK(PathCchAppend(path, 16, L"abc") == HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER));
    CHECK(equal(path, L"C:\\games\\data"));
    CHECK(PathCchAddBackslash(path, 64) == S_OK && PathCchAddBackslash(path, 64) == S_FALSE);
    CHECK(PathCchRemoveBackslash(path, 64) == S_OK && PathCchRemoveBackslash(path, 64) == S_FALSE);
    CHECK(PathCchCombine(path, 64, path, L"\\assets") == S_OK && equal(path, L"C:\\assets"));
    CHECK(PathCchRemoveFileSpec(path, 4) == S_OK && equal(path, L"C:\\"));
    CHECK(PathCchRemoveFileSpec(path, 4) == S_FALSE);
    CHECK(PathCchRemoveBackslash(path, 4) == S_FALSE && equal(path, L"C:\\"));
    CHECK(PathCchCombine(path, 3, L"C:\\", L"long") == HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER));
    CHECK(path[0] == 0);
    CHECK(PathCchCombine(path, 64, L"\\\\host\\share", L"folder") == S_OK);
    CHECK(PathCchRemoveFileSpec(path, 64) == S_OK && equal(path, L"\\\\host\\share"));
    CHECK(PathCchRemoveFileSpec(path, 64) == S_FALSE);

    CHECK(SetEnvironmentVariableW(L"GuestVar", L"DATA"));
    CHECK(ExpandEnvironmentStringsW(L"%GUESTVAR%/a", NULL, 0) == 7);
    CHECK(ExpandEnvironmentStringsW(L"%guestvar%", env, 4) == 5 && !env[0] && env[1] == '2');
    CHECK(ExpandEnvironmentStringsW(L"%guestvar%abc", env, 6) == 8 && equal(env, L"DATAa6789"));
    CHECK(ExpandEnvironmentStringsW(L"X%GuestVar%%missing%%", env, 32) == 16);
    CHECK(equal(env, L"XDATA%missing%%"));
    CHECK(ExpandEnvironmentStringsA("%guestvar%", NULL, 0) == 6);
    CHECK(ExpandEnvironmentStringsA("%guestvar%", narrow, 5) == 6 && narrow[0] == 0);
    CHECK(ExpandEnvironmentStringsA("%guestvar%", narrow, 6) == 5 && narrow[0] == 'D' && narrow[4] == 0);
    CHECK(SetEnvironmentVariableA("token", "%GuestVar%"));
    CHECK(ExpandEnvironmentStringsW(L"%token%", env, 32) == 11 && equal(env, L"%GuestVar%"));
    CHECK(SetEnvironmentVariableW(L"SYMBOL", L"\x20ac"));
    CHECK(ExpandEnvironmentStringsA("%SYMBOL%", narrow, 3) == 2);
    CHECK((BYTE)narrow[0] == 0x80 && !narrow[1]);
    CHECK(PathCchCombine(path, 64, L"C:\\", L"\x03bb\\\x6c34") == S_OK);
    CHECK(PathCchRemoveFileSpec(path, 5) == S_OK && equal(path, L"C:\\\x03bb"));
    CHECK(SetEnvironmentVariableA("guestvar", NULL));
    CHECK(ExpandEnvironmentStringsW(L"%GuestVar%", env, 32) == 11 && equal(env, L"%GuestVar%"));
    return 0x617701;
}
