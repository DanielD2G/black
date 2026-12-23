#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

enum { streams = 8, rounds = 1 << 24 };
static uint32_t results[streams];

static DWORD WINAPI compute(void *arg) {
    for (unsigned i = (uintptr_t)arg; i < streams; i += WORKERS) {
        uint32_t x = 0x9e3779b9u * (i + 1);
        for (unsigned j = 0; j < rounds; ++j) {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
        }
        results[i] = x;
    }
    return 0;
}

#ifdef MIXER
static volatile LONG done;
static DWORD WINAPI mix(void *arg) {
    unsigned count = 0;
    (void)arg;
    do {
        for (unsigned j = 0; j < 256; ++j) YieldProcessor();
        Sleep(0);
        Sleep(1);
        ++count;
    } while (!InterlockedCompareExchange(&done, 0, 0));
    return count;
}
#endif

DWORD entry(void) {
    HANDLE threads[WORKERS];
#ifdef MIXER
    HANDLE mixer = CreateThread(NULL, 0, mix, NULL, 0, NULL);
    if (!mixer) return 1;
#endif
    for (unsigned i = 0; i < WORKERS; ++i) {
        threads[i] = CreateThread(NULL, 0, compute, (void *)(uintptr_t)i, 0, NULL);
        if (!threads[i]) return 2;
    }
    if (WaitForMultipleObjects(WORKERS, threads, TRUE, 30000) != WAIT_OBJECT_0) return 3;
    for (unsigned i = 0; i < WORKERS; ++i)
        if (!CloseHandle(threads[i])) return 4;
#ifdef MIXER
    InterlockedExchange(&done, 1);
    DWORD count;
    if (WaitForSingleObject(mixer, 5000) || !GetExitCodeThread(mixer, &count) || !count) return 5;
    CloseHandle(mixer);
#endif
    uint32_t hash = 0;
    for (unsigned i = 0; i < streams; ++i)
        hash = hash * 16777619u ^ results[i];
    return hash;
}
