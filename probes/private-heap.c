#include <stdint.h>
#include <windows.h>

uint64_t entry(void) {
    HANDLE heap = HeapCreate(0, 0, 0);
    HANDLE fixed = HeapCreate(HEAP_NO_SERIALIZE, 2048, 8192);
    if (!heap || !fixed || heap == fixed || heap == GetProcessHeap()) return 1;
    BYTE *a = HeapAlloc(heap, HEAP_ZERO_MEMORY, 33);
    BYTE *b = HeapAlloc(heap, 0, 80);
    BYTE *c = HeapAlloc(heap, 0, 32);
    if (!a || !b || !c || ((uintptr_t)a & 15) || a[32] || HeapSize(heap, 0, a) != 33) return 2;
    a[32] = 93;
    b[77] = 72;
    c[31] = 11;
    if (HeapReAlloc(heap, HEAP_REALLOC_IN_PLACE_ONLY, a, 96)) return 3;
    if (a[32] != 93 || b[77] != 72 || !HeapFree(heap, 0, b)) return 4;
    BYTE *grown = HeapReAlloc(heap, HEAP_ZERO_MEMORY | HEAP_REALLOC_IN_PLACE_ONLY, a, 128);
    if (grown != a || grown[32] != 93 || grown[125] || c[31] != 11) return 5;
    BYTE *moved = HeapReAlloc(heap, HEAP_ZERO_MEMORY, grown, 180000);
    if (!moved || moved[32] != 93 || moved[179999] || c[31] != 11) return 6;
    if (!HeapValidate(heap, 0, moved) || !HeapValidate(heap, 0, NULL)) return 7;
    BYTE *s = HeapAlloc(fixed, 0, 3072);
    if (!s || HeapReAlloc(fixed, HEAP_REALLOC_IN_PLACE_ONLY, s, 4096) != s) return 14;
    if (!s || HeapAlloc(fixed, 0, 4096)) return 8;
    s[4095] = 31;
    if (HeapReAlloc(fixed, 0, s, 9000) || s[4095] != 31) return 9;
    if (!HeapFree(fixed, 0, s)) return 10;
    s = HeapAlloc(fixed, HEAP_ZERO_MEMORY, 7000);
    if (!s || s[4095] || s[6999]) return 11;
    ULONG mode = 2;
    SIZE_T n = 0;
    if (!HeapSetInformation(heap, HeapCompatibilityInformation, &mode, sizeof(mode))) return 15;
    if (HeapSetInformation(fixed, HeapCompatibilityInformation, &mode, sizeof(mode))) return 16;
    mode = 0;
    if (!HeapQueryInformation(heap, HeapCompatibilityInformation, &mode, sizeof(mode), &n) ||
        mode != 2 || n != sizeof(mode)) return 17;
    if (!HeapFree(heap, 0, c)) return 18;
    BYTE *again = HeapAlloc(heap, HEAP_ZERO_MEMORY, 32);
    if (!again || again[31] || HeapSize(heap, 0, again) != 32) return 19;
    if (SetHandleCount(128) != 128) return 20;
    if (!HeapDestroy(heap) || !HeapValidate(fixed, 0, s)) return 12;
    if (!HeapDestroy(fixed)) return 13;
    return 0x48454150;
}
