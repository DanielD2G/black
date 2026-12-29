#include <stdint.h>
#include <windows.h>

uint64_t entry(void) {
    BYTE *fixed = GlobalAlloc(GPTR, 33);
    if (!fixed || fixed[32] || GlobalSize(fixed) < 33 || GlobalFlags(fixed)) return 1;
    if (GlobalLock(fixed) != fixed || GlobalHandle(fixed) != fixed || !GlobalUnlock(fixed)) return 2;
    fixed[0] = 77;
    HGLOBAL object = GlobalAlloc(GHND, 32);
    if (!object || GlobalSize(object) < 32 || GlobalFlags(object)) return 3;
    BYTE *p = GlobalLock(object);
    if (!p || p[31] || GlobalHandle(p) != object || GlobalLock(object) != p) return 4;
    p[31] = 61;
    if ((GlobalFlags(object) & GMEM_LOCKCOUNT) != 2 || !GlobalUnlock(object)) return 5;
    SetLastError(9);
    if (GlobalUnlock(object) || GetLastError()) return 6;
    if (GlobalUnlock(object) || GetLastError() != ERROR_NOT_LOCKED) return 7;
    HLOCAL local = LocalAlloc(LHND, 48);
    if (!local || LocalSize(local) < 48) return 8;
    HGLOBAL grown = GlobalReAlloc(object, 8192, GHND);
    if (!grown || GlobalSize(grown) < 8192) return 9;
    p = GlobalLock(grown);
    if (!p || p[31] != 61 || p[8191] || GlobalHandle(p) != grown || GlobalUnlock(grown)) return 10;
    if (GlobalDiscard(grown) != grown || !(GlobalFlags(grown) & GMEM_DISCARDED)) return 11;
    if (GlobalSize(grown) || GlobalLock(grown)) return 12;
    if (GlobalFree(grown) || fixed[0] != 77 || GlobalFree(fixed)) return 13;
    p = LocalLock(local);
    if (!p || LocalHandle(p) != local || (LocalFlags(local) & LMEM_LOCKCOUNT) != 1) return 14;
    p[0] = 12;
    if (LocalUnlock(local) || GetLastError()) return 15;
    local = LocalReAlloc(local, 96, LHND);
    if (!local || !(p = LocalLock(local)) || p[0] != 12 || p[95]) return 16;
    if (LocalUnlock(local) || LocalFree(local)) return 17;
    return 42;
}
