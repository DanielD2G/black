// Black has this function, but only for 64 bits, where the tables that it looks
// into exist. Nobody knows what it takes off the stack here, so a program can
// import it, and stops at the call.
#define WIN32_LEAN_AND_MEAN
#include <stdint.h>
#include <windows.h>

__declspec(dllimport) void *__stdcall RtlLookupFunctionEntry(void *at, void **base, void *history);

uint32_t __stdcall entry(void) {
    void *base = 0;
    if (GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "RtlLookupFunctionEntry")) return 1;
    return RtlLookupFunctionEntry((void *)entry, &base, 0) ? 2 : 3;
}
