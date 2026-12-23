#define WIN32_LEAN_AND_MEAN
#include <windows.h>

__declspec(dllimport) char *strstr(const char *, const char *);

DWORD entry(void) {
    char *p = VirtualAlloc(NULL, 3 * 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    DWORD old;
    if (!p || !VirtualProtect(p + 8192, 4096, PAGE_NOACCESS, &old)) return 1;
    char *text = p + 4093;
    char *needle = p + 8189;
    for (int i = 0; i < 11; ++i) text[i] = "aabaaba\xff\x80z"[i];
    needle[2] = 0;
    for (unsigned i = 0; i < 32768; ++i) {
        // Identical addresses with different bytes, including non-UTF-8.
        needle[0] = (i & 1) ? 'a' : (char)0xff;
        needle[1] = (i & 1) ? 'b' : (char)0x80;
        if (strstr(text, needle) != text + ((i & 1) ? 1 : 7)) return 2;
        if (strstr(text, "abaac") || strstr(text, "") != text) return 3;
        if (strstr(text, text + 5) != text + 5 || strstr(needle, text)) return 4;
    }
    if (!VirtualFree(p, 0, MEM_RELEASE)) return 5;
    return 42;
}
