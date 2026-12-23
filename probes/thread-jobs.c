#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// Six consumers share one wake queue. Four unrelated sleepers use three
// other condition variables. The producer can also steal while waiting for
// the last completion, so a lost job is distinct from an idle consumer.
enum { workers = 6, peers = 10, rounds = 10000, width = 32 };
static CRITICAL_SECTION lock;
static CONDITION_VARIABLE waiters[4];
static LONG started, finished, pending, top, bottom;
static DWORD slots[256], seen[rounds];

static BOOL steal(void) {
    LONG t = __atomic_load_n(&top, __ATOMIC_ACQUIRE);
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    if (t >= __atomic_load_n(&bottom, __ATOMIC_ACQUIRE)) return FALSE;
    DWORD id = __atomic_load_n(&slots[t & 255], __ATOMIC_RELAXED);
    if (!__atomic_compare_exchange_n(&top, &t, t + 1, FALSE, __ATOMIC_SEQ_CST,
                                     __ATOMIC_RELAXED)) return FALSE;
    if (!id || id > rounds * width) ExitProcess(11);
    --id;
    DWORD bit = 1u << (id % width);
    if (__atomic_fetch_or(&seen[id / width], bit, __ATOMIC_RELAXED) & bit) ExitProcess(12);
    InterlockedDecrement(&pending);
    return TRUE;
}

static DWORD WINAPI peer(void *arg) {
    uintptr_t index = (uintptr_t)arg;
    unsigned group = index < workers ? 0 : 1 + (index - workers) % 3;
    EnterCriticalSection(&lock);
    InterlockedIncrement(&started);
    for (;;) {
        while (!finished && (group || __atomic_load_n(&top, __ATOMIC_ACQUIRE)
                                    >= __atomic_load_n(&bottom, __ATOMIC_ACQUIRE))) {
            if (!SleepConditionVariableCS(&waiters[group], &lock, INFINITE)) {
                LeaveCriticalSection(&lock);
                return 1;
            }
        }
        if (finished) break;
        LeaveCriticalSection(&lock);
        while (steal()) {}
        EnterCriticalSection(&lock);
    }
    LeaveCriticalSection(&lock);
    return 0;
}

DWORD entry(void) {
    HANDLE threads[peers];
    InitializeCriticalSection(&lock);
    for (unsigned i = 0; i < 4; ++i) InitializeConditionVariable(&waiters[i]);
    for (uintptr_t i = 0; i < peers; ++i) {
        threads[i] = CreateThread(NULL, 0, peer, (void *)i, 0, NULL);
        if (!threads[i]) return 1;
    }
    while (__atomic_load_n(&started, __ATOMIC_ACQUIRE) < peers) SwitchToThread();
    for (unsigned i = 0; i < rounds; ++i) {
        InterlockedExchange(&pending, width);
        for (unsigned j = 0; j < width; ++j) {
            DWORD b = i * width + j;
            __atomic_store_n(&slots[b & 255], b + 1, __ATOMIC_RELAXED);
            __atomic_store_n(&bottom, b + 1, __ATOMIC_RELEASE);
            if (j == 0) {
                EnterCriticalSection(&lock);
                WakeConditionVariable(&waiters[0]);
                LeaveCriticalSection(&lock);
            }
        }
        for (unsigned spins = 0; __atomic_load_n(&pending, __ATOMIC_ACQUIRE); ++spins) {
            if (!steal()) YieldProcessor();
            if (spins == 10000000) return 2;
        }
        if (seen[i] != UINT32_MAX) return 3;
    }
    EnterCriticalSection(&lock);
    finished = 1;
    for (unsigned i = 0; i < 4; ++i) WakeAllConditionVariable(&waiters[i]);
    LeaveCriticalSection(&lock);
    if (WaitForMultipleObjects(peers, threads, TRUE, 10000)) return 4;
    for (unsigned i = 0; i < peers; ++i) {
        DWORD status;
        if (!GetExitCodeThread(threads[i], &status) || status) return 5;
        CloseHandle(threads[i]);
    }
    DeleteCriticalSection(&lock);
    return 0x4a4f4253;
}
