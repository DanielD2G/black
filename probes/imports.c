#include <windows.h>

__declspec(dllimport) ULONG_PTR WINAPI BlackMissingProcedure(void);
__declspec(dllimport) ULONG_PTR WINAPI BlackMissingOrdinal(void);

// Keep one direct IAT lookup visible to the static inspector. The other
// lookups may share a pointer hoisted into a register by the compiler.
static __attribute__((noinline)) FARPROC lookup(HMODULE kernel) {
    return GetProcAddress(kernel, "GetTickCount64");
}

ULONG_PTR entry(void) {
    HMODULE kernel = LoadLibraryW(L"kernel32.dll");
    if (!kernel || !lookup(kernel)) return 1;
    SetLastError(0);
    if (GetProcAddress(kernel, "BlackMissingProcedure") ||
        GetLastError() != ERROR_PROC_NOT_FOUND) return 2;
    SetLastError(0);
    if (GetProcAddress(kernel, MAKEINTRESOURCEA(61337)) ||
        GetLastError() != ERROR_PROC_NOT_FOUND) return 3;
    for (int i = 0; i < 2; i++) {
        SetLastError(0);
        if (BlackMissingProcedure() || GetLastError() != ERROR_PROC_NOT_FOUND) return 4;
        SetLastError(0);
        if (BlackMissingOrdinal() || GetLastError() != ERROR_PROC_NOT_FOUND) return 5;
    }
    return 0x494d5054;
}
