#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <wintrust.h>
#include <softpub.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
static BYTE data[4096];
static WINTRUST_DATA trust;
static WINTRUST_FILE_INFO file;

uint64_t entry(void) {
    char a[MAX_PATH];
    WCHAR w[MAX_PATH];
    CHECK(GetModuleFileNameA(NULL, a, MAX_PATH) && GetModuleFileNameW(NULL, w, MAX_PATH));
    DWORD unused = 1;
    HMODULE base = GetModuleHandleW(L"kernelbase.dll");
    DWORD (WINAPI *size_w)(LPCWSTR, LPDWORD) = (void *)GetProcAddress(base, "GetFileVersionInfoSizeW");
    DWORD n = GetFileVersionInfoSizeA(a, &unused);
    CHECK(size_w && size_w(w, NULL) == n && GetProcAddress(base, "GetProcessMemoryInfo"));
    CHECK(GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "RegEnumValueW"));
    CHECK(n && n <= sizeof data && !unused && n == GetFileVersionInfoSizeW(w, NULL));
    CHECK(!GetFileVersionInfoA(a, 0, n-1, data) && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(GetFileVersionInfoW(w, 0, n, data));
    VS_FIXEDFILEINFO *fixed;
    UINT size;
    CHECK(VerQueryValueW(data, L"\\", (void **)&fixed, &size));
    CHECK(size == sizeof *fixed && fixed->dwFileVersionMS == 0x40003);
    char *name;
    CHECK(VerQueryValueA(data, "\\StringFileInfo\\040904e4\\ProductName", (void **)&name, &size));
    CHECK(size == 12 && name[0] == 'B' && !name[11]);
    CHECK(!VerQueryValueA(data, "\\Missing", (void **)&name, &size) && !size);
    GUID verify = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    CHECK(WinVerifyTrust(NULL, &verify, NULL) == E_INVALIDARG);
    file.cbStruct = sizeof file;
    file.pcwszFilePath = w;
    trust.cbStruct = sizeof trust;
    trust.dwUIChoice = WTD_UI_NONE;
    trust.dwUnionChoice = WTD_CHOICE_FILE;
    trust.pFile = &file;
    trust.dwStateAction = WTD_STATEACTION_VERIFY;
    CHECK(WinVerifyTrust(NULL, &verify, &trust) == TRUST_E_NOSIGNATURE);
    CHECK(!WTHelperProvDataFromStateData(trust.hWVTStateData));
    CHECK(!WTHelperGetProvSignerFromChain(NULL, 0, FALSE, 0));
    CHECK(!WTHelperGetProvCertFromChain(NULL, 0));
    trust.dwStateAction = WTD_STATEACTION_CLOSE;
    CHECK(!WinVerifyTrust(NULL, &verify, &trust) && !trust.hWVTStateData);
    return 0x4d455431;
}
