#include <stdint.h>
#include <windows.h>

enum { WORKERS = 8, ROUNDS = 1024 };
static HANDLE heap, gate;
static BYTE *exchange[WORKERS];
static uint32_t results[WORKERS];

static DWORD WINAPI worker(void *arg) {
    DWORD id = (DWORD)(uintptr_t)arg;
    if (WaitForSingleObject(gate, INFINITE) != WAIT_OBJECT_0) return 10;
    BYTE *other = exchange[id];
    if (HeapSize(heap, 0, other) != 97 + id || other[96 + id] != 127 + id ||
        !HeapFree(heap, 0, other)) return 11;
    uint32_t sum = 0;
    for (DWORD i = 0; i < ROUNDS; ++i) {
        SIZE_T n = 33 + ((i + id) & 63);
        BYTE *p = HeapAlloc(heap, HEAP_ZERO_MEMORY, n);
        if (!p || ((uintptr_t)p & 15) || p[0] || p[n - 1] || HeapSize(heap, 0, p) != n)
            return 12;
        p[0] = id + 1;
        p[n - 1] = i;
        p = HeapReAlloc(heap, HEAP_ZERO_MEMORY, p, n + 80);
        if (!p || p[0] != id + 1 || p[n - 1] != (BYTE)i || p[n] || p[n + 79] ||
            HeapSize(heap, 0, p) != n + 80) return 13;
        sum += p[0] + p[n - 1];
        if (!HeapFree(heap, 0, p)) return 14;
        BYTE *q = _aligned_malloc(73, 64);
        if (!q || ((uintptr_t)q & 63)) return 15;
        q[72] = i + id;
        q = _aligned_realloc(q, 153, 128);
        if (!q || ((uintptr_t)q & 127) || q[72] != (BYTE)(i + id)) return 16;
        sum += q[72];
        _aligned_free(q);
    }
    exchange[id] = malloc(32);
    if (!exchange[id]) return 17;
    exchange[id][31] = id + 1;
    results[id] = sum;
    return 0;
}

uint64_t entry(void) {
    HANDLE threads[WORKERS];
    heap = GetProcessHeap();
    gate = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!heap || !gate) return 1;
    for (DWORD i = 0; i < WORKERS; ++i) {
        exchange[i] = HeapAlloc(heap, 0, 97 + i);
        if (!exchange[i]) return 2;
        exchange[i][96 + i] = 127 + i;
        threads[i] = CreateThread(NULL, 0, worker, (void *)(uintptr_t)i, 0, NULL);
        if (!threads[i]) return 3;
    }
    if (!SetEvent(gate) || WaitForMultipleObjects(WORKERS, threads, TRUE, INFINITE) != WAIT_OBJECT_0)
        return 4;
    uint32_t total = 0;
    for (DWORD i = 0; i < WORKERS; ++i) {
        DWORD code;
        if (!GetExitCodeThread(threads[i], &code) || !CloseHandle(threads[i])) return 5;
        if (code) return code;
        if (exchange[i][31] != i + 1 || !HeapValidate(heap, 0, exchange[i])) return 6;
        free(exchange[i]);
        total += results[i];
    }
    if (!CloseHandle(gate) || total != ROUNDS * (WORKERS * 255 + 36)) return 7;
    return 0x43525438;
}
