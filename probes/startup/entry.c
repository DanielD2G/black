#include <stdint.h>
#include <windows.h>
typedef uint32_t (WINAPI *Entry)(void);
uint64_t entry(void) {
    const HMODULE dll = LoadLibraryA("Startup.dll");
    if (!dll) return 1;
#ifdef HOT
    const Entry run = (Entry)(uintptr_t)GetProcAddress(dll, "steady");
#else
    const Entry run = (Entry)(uintptr_t)GetProcAddress(dll, "startup");
#endif
    if (!run) return 2;
    return run();
}
