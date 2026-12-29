#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

DWORD entry(void) {
#ifdef FLUSH
    HANDLE process = GetCurrentProcess();
    unsigned count = 0;
    for (unsigned i = 0; i < 120000; ++i)
        count += FlushInstructionCache(process, NULL, 0) != 0;
    return count == 120000 ? 0x464c5553u : 1;
#elif defined(SECTION)
    CRITICAL_SECTION cs;
    InitializeCriticalSection(&cs);
    unsigned count = 0;
    for (unsigned i = 0; i < 60000; ++i) {
        EnterCriticalSection(&cs);
        count += cs.RecursionCount;
        LeaveCriticalSection(&cs);
    }
    DeleteCriticalSection(&cs);
    return count == 60000 ? 0x43524954u : 1;
#else
#ifdef DYNAMIC
    typedef DWORD (WINAPI *ReadThread)(void);
    HMODULE k = GetModuleHandleW(L"kernel32.dll");
    if (!k)
        return 2;
    ReadThread tid = (ReadThread)(uintptr_t)GetProcAddress(k, "GetCurrentThreadId");
    if (!tid || (FARPROC)(uintptr_t)tid != GetProcAddress(k, "GetCurrentThreadId"))
        return 3;
#else
    DWORD (WINAPI *tid)(void) = GetCurrentThreadId;
#endif
    unsigned count = 0;
    for (unsigned i = 0; i < 120000; ++i)
        count += tid();
    return count == 120000 ? 0x494d5054u : 4;
#endif
}
