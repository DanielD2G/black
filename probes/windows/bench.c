#include <windows.h>
#include <stdint.h>

typedef DWORD(WINAPI *Function)(void);

uint64_t entry(void) {
    DWORD value = 17;
#ifdef WITH_DLL
    HMODULE module = LoadLibraryA("HighWindow.dll");
    if (!module || (uintptr_t)module < 0x600000000000ULL) return 1;
    Function fn = (Function)(uintptr_t)GetProcAddress(module, "sample");
    if (!fn || fn() != 17) return 2;
#ifdef MODIFY_DLL
    volatile unsigned char *p = (volatile unsigned char *)(uintptr_t)fn;
    if (p[0] != 0xb8 || p[1] != 17) return 3;
    p[1] = 23;
    if (fn() != 23) return 4;
    value = fn();
#endif
#endif
    volatile uint32_t stack = value;
    for (unsigned i = 0; i < 35000; ++i) {
        stack ^= (stack << 5) + i + 971;
    }
    return stack;
}
