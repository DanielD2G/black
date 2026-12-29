#include <stdint.h>
#include <windows.h>

typedef DWORD (WINAPI *Function)(DWORD,DWORD,DWORD,DWORD,DWORD);
#ifdef STATIC_IMPORT
__declspec(dllimport) DWORD WINAPI evaluate(DWORD,DWORD,DWORD,DWORD,DWORD);
#endif
static Function function;
static volatile DWORD child;

static DWORD WINAPI worker(void *arg) {
    child = function(1,2,3,4,5);
    return 0x12345678;
}

uint64_t entry(void) {
#ifdef STATIC_IMPORT
    if (evaluate(1,2,3,4,5) != 22) return 1;
    if (evaluate(2,2,3,4,5) != 23) return 2;
    HMODULE lib = GetModuleHandleA("check.dll");
#else
    HMODULE lib = LoadLibraryW(L"Check.DLL");
#endif
    if (!lib || lib == GetModuleHandleW(NULL)) return 3;
    if (LoadLibraryA("Check") != lib) return 4;
    if (!FreeLibrary(lib)) return 5;
    function = (Function)GetProcAddress(lib,"evaluate");
    if (!function || GetProcAddress(lib, (LPCSTR)1) != (FARPROC)function) return 6;
    if (GetProcAddress(lib,"unknown") != NULL || GetLastError() != 127) return 7;
    HMODULE from_address;
    if (!GetModuleHandleExA(6,(const char *)function,&from_address) || from_address != lib) return 8;
    char path[128];
    if (!GetModuleFileNameA(lib,path,sizeof(path))) return 9;
    if (function(1,2,3,4,5) != 22) return 10;
    HANDLE thread = CreateThread(NULL,0,worker,NULL,0,NULL);
    if (!thread || WaitForSingleObject(thread, INFINITE) != WAIT_OBJECT_0) return 11;
    if (child != 23 || function(1,2,3,4,5) != 24) return 12;
    DWORD code;
    if (!GetExitCodeThread(thread, &code) || code != 0x12345678 || !CloseHandle(thread)) return 13;
#ifndef STATIC_IMPORT
    LPTHREAD_START_ROUTINE leave = (LPTHREAD_START_ROUTINE)GetProcAddress(lib, "leave");
    if (!leave || LoadLibraryA("Check") != lib) return 14;
    volatile DWORD events = 0;
    for (DWORD i = 0; i < 2; ++i) {
        thread = CreateThread(NULL,0,leave,(void *)&events,CREATE_SUSPENDED,NULL);
        if (!thread || !GetExitCodeThread(thread, &code) || code != STILL_ACTIVE) return 15;
        if (ResumeThread(thread) != 1 || WaitForSingleObject(thread, INFINITE) != WAIT_OBJECT_0) return 16;
        if (!GetExitCodeThread(thread, &code) || code != 0x81234567 || !CloseHandle(thread)) return 17;
        // DllMain then TLS, first for thread detach, then process detach on the last reference.
        if (events != (i ? 0x1234 : 0x12)) return 18;
        if (GetModuleHandleA("check.dll") != (i ? NULL : lib)) return 19;
    }
#endif
    return 42;
}
