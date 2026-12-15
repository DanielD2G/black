#include <stdint.h>
#include <windows.h>
#include <psapi.h>

static DWORD pressure(void) {
    PROCESS_MEMORY_COUNTERS before, after;
    if (!GetProcessMemoryInfo(GetCurrentProcess(), &before, sizeof(before))) return 5;
    HANDLE heap = HeapCreate(0, 0, 0);
    if (!heap) return 1;
    DWORD sum = 0;
    for (DWORD i = 1; i <= 128; ++i) {
        SIZE_T size = (16 + i) * 65536;
        BYTE *p = HeapAlloc(heap, 0, size);
        if (!p || HeapSize(heap, 0, p) != size) return 2;
        p[size - 1] = (BYTE)i;
        sum += ((volatile BYTE *)p)[size - 1];
        if (!HeapFree(heap, 0, p)) return 3;
    }
    if (!HeapDestroy(heap) || sum != 8256) return 4;
    if (!GetProcessMemoryInfo(GetCurrentProcess(), &after, sizeof(after)) ||
        after.PagefileUsage != before.PagefileUsage) return 6;
    SIZE_T peak = after.PeakPagefileUsage - before.PagefileUsage;
    // Host RSS and page faults vary across store replay runs.
    SecureZeroMemory(&before, sizeof(before));
    SecureZeroMemory(&after, sizeof(after));
#ifdef HEAP_PRESSURE_ONLY
    return (DWORD)peak;
#else
    return peak > (16 << 20) ? 7 : 0;
#endif
}

#ifndef HEAP_PRESSURE_ONLY
enum { WORKERS = 4, SLOTS = 32, ROUNDS = 24 };
static HANDLE shared, ready[WORKERS], gate;
static HGLOBAL object;

static DWORD WINAPI worker(void *arg) {
    DWORD id = (DWORD)(uintptr_t)arg;
    BYTE *data = GlobalLock(object);
    if (!data || GlobalHandle(data) != object) return 11;
    data[id] = (BYTE)(id + 1);
    if (!SetEvent(ready[id]) || WaitForSingleObject(gate, INFINITE) != WAIT_OBJECT_0) return 12;
    if (data[id] != id + 1) return 13;
    GlobalUnlock(object);
    BYTE *slots[SLOTS];
    for (DWORD round = 0; round < ROUNDS; ++round) {
        for (DWORD i = 0; i < SLOTS; ++i) {
            SIZE_T n = 33 + ((round * 193 + i * 67 + id * 13) & 2047);
            slots[i] = HeapAlloc(shared, HEAP_ZERO_MEMORY, n);
            if (!slots[i] || slots[i][n - 1] || ((uintptr_t)slots[i] & 15)) return 14;
            slots[i][0] = (BYTE)(i + id);
            slots[i][n - 1] = (BYTE)(round + 1);
        }
        for (DWORD i = 0; i < SLOTS; i += 2)
            if (!HeapFree(shared, 0, slots[i])) return 15;
        SwitchToThread();
        for (DWORD i = 1; i < SLOTS; i += 2) {
            SIZE_T n = 33 + ((round * 193 + i * 67 + id * 13) & 2047);
            BYTE *p = HeapReAlloc(shared, HEAP_ZERO_MEMORY, slots[i], n + 257);
            if (!p || p[0] != i + id || p[n - 1] != round + 1 || p[n] || p[n + 256]) return 16;
            if (!HeapFree(shared, 0, p)) return 17;
        }
    }
    return HeapAlloc(shared, 0, (id + 1) << 20) ? 0 : 18;
}

static DWORD threads(void) {
    HANDLE workers[WORKERS];
    ULONG mode = 2;
    shared = HeapCreate(0, 0, 0);
    gate = CreateEventW(NULL, TRUE, FALSE, NULL);
    object = GlobalAlloc(GHND | GMEM_DISCARDABLE, WORKERS);
    if (!shared || !gate || !object ||
        !HeapSetInformation(shared, HeapCompatibilityInformation, &mode, sizeof(mode))) return 21;
    for (DWORD i = 0; i < WORKERS; ++i) {
        ready[i] = CreateEventW(NULL, FALSE, FALSE, NULL);
        workers[i] = CreateThread(NULL, 0, worker, (void *)(uintptr_t)i, 0, NULL);
        if (!ready[i] || !workers[i]) return 22;
    }
    for (DWORD i = 0; i < WORKERS; ++i) {
        HANDLE signals[] = {ready[i], workers[i]};
        if (WaitForMultipleObjects(2, signals, FALSE, INFINITE) != WAIT_OBJECT_0) return 23;
    }
    if (GlobalFlags(object) != (GMEM_DISCARDABLE | WORKERS) || GlobalDiscard(object)) return 24;
    if (!SetEvent(gate) || WaitForMultipleObjects(WORKERS, workers, TRUE, INFINITE) != WAIT_OBJECT_0)
        return 25;
    for (DWORD i = 0; i < WORKERS; ++i) {
        DWORD code;
        if (!GetExitCodeThread(workers[i], &code)) return 26;
        if (code) return code;
        if (!CloseHandle(workers[i]) || !CloseHandle(ready[i])) return 27;
    }
    if (!CloseHandle(gate) || !HeapValidate(shared, 0, NULL) || !HeapDestroy(shared)) return 28;
    if (GlobalFlags(object) != GMEM_DISCARDABLE || GlobalDiscard(object) != object ||
        GlobalFlags(object) != (GMEM_DISCARDABLE | GMEM_DISCARDED)) return 29;
    if (GlobalLock(object) || GetLastError() != ERROR_DISCARDED ||
        GlobalReAlloc(object, 64, GHND) != object) return 30;
    BYTE *data = GlobalLock(object);
    if (!data || data[0] || data[63] || GlobalUnlock(object) || GetLastError() || GlobalFree(object))
        return 31;
    return 0;
}

static int resize(void) {
    HANDLE h = HeapCreate(0, 4096, 131072);
    if (!h) return 41;
    BYTE *a = HeapAlloc(h, 0, 4097);
    BYTE *b = HeapAlloc(h, 0, 16384);
    BYTE *guard = HeapAlloc(h, 0, 1024);
    if (!a || !b || !guard) return 42;
    a[4096] = 97;
    guard[0] = 55;
    if (HeapReAlloc(h, HEAP_REALLOC_IN_PLACE_ONLY, a, 16000) || !HeapFree(h, 0, b)) return 43;
    if (HeapReAlloc(h, HEAP_REALLOC_IN_PLACE_ONLY | HEAP_ZERO_MEMORY, a, 16000) != a ||
        a[4096] != 97 || a[4097] || a[15999] || guard[0] != 55) return 44;
    if (HeapReAlloc(h, 0, a, 262144) || HeapSize(h, 0, a) != 16000 || a[4096] != 97) return 45;
    if (!HeapFree(h, 0, NULL) || !HeapDestroy(h)) return 46;
    HANDLE process = GetProcessHeap();
    HGLOBAL block = GlobalAlloc(GHND, 256);
    BYTE *p = GlobalLock(block);
    void *fence = HeapAlloc(process, 0, 16);
    if (!p || !fence || HeapSize(process, 0, p) != 256 || !HeapValidate(process, 0, p)) return 47;
    p[16] = 3;
    p[80] = 7;
    if (GlobalReAlloc(block, 33, 0) != block || GlobalReAlloc(block, 192, GMEM_ZEROINIT) != block ||
        GlobalSize(block) != 192 || p[16] != 3 || p[80] || GlobalHandle(p) != block) return 48;
    if (GlobalUnlock(block) || GetLastError() || GlobalFree(block) || !HeapFree(process, 0, fence))
        return 49;
    return 0;
}
#endif

uint64_t entry(void) {
    DWORD status = pressure();
#ifndef HEAP_PRESSURE_ONLY
    if (!status) status = resize();
    if (!status) status = threads();
#endif
    return status ? status : 0x48535452;
}
