#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

__declspec(dllimport) int isspace(int c);
__declspec(dllimport) int isdigit(int c);

DWORD entry(void) {
#ifndef NO_WINDOWS
    void *pages[256];
    for (unsigned i = 0; i < 256; ++i) {
        pages[i] = VirtualAlloc(NULL, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if (!pages[i]) return 1;
    }
#endif
    unsigned spaces = 0, digits = 0;
    for (unsigned i = 0; i < 131072; ++i) {
        int c = (int)(i & 255);
        spaces += isspace(c) != 0;
        digits += isdigit(c) != 0;
    }
#ifndef NO_WINDOWS
    for (unsigned i = 0; i < 256; ++i)
        if (!VirtualFree(pages[i], 0, MEM_RELEASE)) return 2;
#endif
    return spaces << 16 | digits;
}
