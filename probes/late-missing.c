// No import library on disk for the last link. Not even the first DllMain may run.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#ifdef PLUGIN
__declspec(dllimport) int absent(void);
__declspec(dllexport) int use_absent(void) { return absent(); }
BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, void *reserved) {
    (void)module, (void)reserved;
    if (reason == DLL_PROCESS_ATTACH)
        ExitProcess(1);
    return TRUE;
}
#else
DWORD WINAPI entry(void) {
#ifdef _WIN64
    const char *name = "late-missing.dll";
#else
    const char *name = "narrow-late-missing.dll";
#endif
    for (int i = 0; i != 2; i++) {
        if (LoadLibraryA(name) || GetLastError() != ERROR_MOD_NOT_FOUND)
            return 2;
        if (GetModuleHandleA(name))
            return 3;
    }
    return 0x126;
}
#endif
