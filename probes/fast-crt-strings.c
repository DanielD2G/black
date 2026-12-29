#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <string.h>
#include <wchar.h>

static HANDLE ready[2], go;

static int same(const void *a, const void *b, size_t n) {
    const unsigned char *x = a, *y = b;
    while (n && *x == *y) ++x, ++y, --n;
    return !n;
}

// The two threads copy different names at the same time.
static DWORD WINAPI copy_worker(void *arg) {
    const unsigned lane = (unsigned)(uintptr_t)arg;
    char src[24] = "0123456789abcdef";
    char out[257];
    if (!SetEvent(ready[lane]) || WaitForSingleObject(go, 10000)) return 1;
    for (unsigned i = 0; i < 60000; ++i) {
        const unsigned n = i & 1 ? 256 : 8;
        src[0] = (char)('A' + ((i + lane) & 15));
        out[n] = '!';
        out[n - 1] = '+';
        if (strncpy(out, src, n) != out || out[n] != '!' || out[0] != src[0]) return 2;
        if (n == 8 ? out[7] != '7' : (out[15] != 'f' || out[16] || out[255])) return 3;
        if (strcpy_s(out, 17, src) || out[0] != src[0] || out[16]) return 4;
    }
    for (unsigned n = 0; n <= 256; ++n) {
        for (unsigned j = 0; j < sizeof(out); ++j) out[j] = '+';
        if (strncpy(out, src, n) != out) return 5;
        for (unsigned j = 0; j < sizeof(out); ++j) {
            if (out[j] != (j >= n ? '+' : j < 16 ? src[j] : 0)) return 6;
        }
    }
    return 0;
}

static DWORD narrow(void) {
    char out[16] = "???????????????";
    if (strcpy(out, "ab") != out || !same(out, "ab\0????????????", 16)) return 0x11;
    if (strcat(out, "cd") != out || !same(out, "abcd\0??????????", 16)) return 0x12;
    if (strncat(out, "efgh", 2) != out || !same(out, "abcdef\0????????", 16)) return 0x13;
    if (strncat(out, "x", 0) != out || !same(out, "abcdef\0????????", 16)) return 0x14;
    if (strcat_s(out, 16, "g") || !same(out, "abcdefg\0???????", 16)) return 0x15;
    if (strncat_s(out, 16, "hijk", 1) || !same(out, "abcdefgh\0??????", 16)) return 0x16;
    if (strcpy_s(out, 4, "xyz") || !same(out, "xyz\0efgh\0??????", 16)) return 0x17;
    if (strncpy_s(out, 16, "12345", 2) || !same(out, "12\0\0efgh\0??????", 16)) return 0x18;
    if (strncpy_s(out, 5, "12345", _TRUNCATE) != 80 || !same(out, "1234\0fgh\0??????", 16)) return 0x19;
    if (strncat_s(out, 6, "67", _TRUNCATE) != 80 || !same(out, "12346\0gh\0??????", 16)) return 0x1a;
    if (strrchr("a/b/c", '/') == NULL || same(strrchr("a/b/c", '/'), "/c", 3) == 0) return 0x1b;
    if (strrchr(out, 'z') || strrchr(out, 0) != out + 5) return 0x1c;
    return 0;
}

static DWORD wide(void) {
    wchar_t out[12] = L"???????????";
    if (wcsncpy(out, L"\x3b1\x100", 4) != out || !same(out, L"\x3b1\x100\0\0???????", 24)) return 0x21;
    if (wcscpy_s(out, 4, L"a\x100z") || !same(out, L"a\x100z\0???????", 24)) return 0x22;
    if (wcscat_s(out, 12, L"bc") || !same(out, L"a\x100zbc\0?????", 24)) return 0x23;
    if (wcsncat_s(out, 12, L"def", 1) || !same(out, L"a\x100zbcd\0????", 24)) return 0x24;
    if (wcsncpy_s(out, 12, L"xyz", 2) || !same(out, L"xy\0bcd\0????", 24)) return 0x25;
    if (wcsncpy_s(out, 3, L"xyz", _TRUNCATE) != 80 || !same(out, L"xy\0bcd\0????", 24)) return 0x26;
    return 0;
}

// A name may end with the memory of the program, however large its copy is.
static DWORD edge(void) {
    char *page = VirtualAlloc(NULL, 8192, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    char out[64];
    DWORD old;
    if (!page || !VirtualProtect(page + 4096, 4096, PAGE_NOACCESS, &old)) return 0x31;
    page[4092] = 'a';
    page[4093] = 'b';
    if (strncpy(out, page + 4092, 64) != out || !same(out, "ab\0\0\0\0\0\0", 8)) return 0x32;
    if (strcpy_s(out, 64, page + 4092) || !same(out, "ab", 3)) return 0x33;
    if (wcscpy_s((wchar_t *)out, 32, (wchar_t *)(page + 4092)) || !same(out, "ab\0", 4)) return 0x34;
    if (strcpy(page + 4093, "yz") != page + 4093 || !same(page + 4092, "ayz", 4)) return 0x35;
    return VirtualFree(page, 0, MEM_RELEASE) ? 0 : 0x36;
}

DWORD entry(void) {
    HANDLE threads[2];
    DWORD code;
    if ((code = narrow()) || (code = wide()) || (code = edge())) return code;
    go = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!go) return 6;
    for (uintptr_t i = 0; i < 2; ++i) {
        ready[i] = CreateEventW(NULL, TRUE, FALSE, NULL);
        threads[i] = CreateThread(NULL, 0, copy_worker, (void *)i, 0, NULL);
        if (!threads[i] || !ready[i]) return 7;
    }
    if (WaitForMultipleObjects(2, ready, TRUE, 10000) || !SetEvent(go) ||
        WaitForMultipleObjects(2, threads, TRUE, 20000)) return 8;
    for (unsigned i = 0; i < 2; ++i) {
        if (!GetExitCodeThread(threads[i], &code) || code) return 0x40 + code;
        CloseHandle(threads[i]);
        CloseHandle(ready[i]);
    }
    CloseHandle(go);
    return 0x5354524e;
}
