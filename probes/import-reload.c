#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#ifdef LIBRARY
__declspec(dllexport) DWORD WINAPI next(void) {
    static DWORD value = 40;
    return ++value;
}
#else
typedef DWORD (WINAPI *Read)(void);
extern Read volatile slot __asm__("__imp_GetCurrentThreadId");
extern DWORD WINAPI dispatch(Read first, Read second);
__asm__(".text\n.globl dispatch\ndispatch: jmp *%rcx\n");

static DWORD WINAPI fixed(void) { return 42; }
static volatile LONG ready;

static DWORD WINAPI worker(void *unused) {
    (void)unused;
    DWORD id = GetCurrentThreadId();
    InterlockedIncrement(&ready);
    while (ready < 2)
        Sleep(1);
    for (unsigned i = 0; i != 4096; ++i)
        if (dispatch(slot, fixed) != id)
            return 1;
    return 42;
}

DWORD entry(void) {
    DWORD old, result, other;
    Read original = slot;
    if (!VirtualProtect((void *)&slot, sizeof slot, PAGE_READWRITE, &old))
        return 1;
    for (unsigned pass = 0; pass != 2; ++pass) {
        HMODULE lib = LoadLibraryA("import-reload.dll");
        if (!lib)
            return 2;
        Read read = (Read)(void *)GetProcAddress(lib, "next");
        if (!read)
            return 3;
        for (unsigned i = 0; i != 64; ++i) {
            slot = i < 62 ? original : read;
            if (dispatch(slot, fixed) != (i < 62 ? GetCurrentThreadId() : i - 21))
                return 4;
        }
        slot = original;
        if (!FreeLibrary(lib) || GetModuleHandleA("import-reload.dll"))
            return 5;
    }
    if (!VirtualProtect((void *)&slot, sizeof slot, old, &other))
        return 6;
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    if (!thread || worker(NULL) != 42 || WaitForSingleObject(thread, 10000) ||
        !GetExitCodeThread(thread, &result) || result != 42)
        return 7;
    CloseHandle(thread);
    // Rewrite the same register jump from RCX to RDX.
    BYTE *code = (BYTE *)(void *)dispatch;
    if (!VirtualProtect(code, 2, PAGE_EXECUTE_READWRITE, &old))
        return 8;
    code[1] = 0xe2;
    if (!FlushInstructionCache(GetCurrentProcess(), code, 2) ||
        !VirtualProtect(code, 2, old, &other))
        return 9;
    return dispatch(original, fixed);
}
#endif
