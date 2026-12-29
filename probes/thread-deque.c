#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// One Chase-Lev owner and seven thieves. Drain each batch before reusing
// slots. A thief may still be reading a slot when its CAS loses, so even
// slot accesses are atomic. The monotonic top never wraps in this run.
enum { thieves = 7, jobs = 10000000, batch = 64, capacity = 256 };
_Static_assert(jobs % batch == 0 && batch < capacity, "invalid batch");
typedef struct { LONG value; char pad[124]; } Line;
static Line top, bottom, ready, done, remaining;
static DWORD slots[capacity], seen[jobs / 32], stolen[thieves];
static HANDLE start;

static void push(DWORD id) {
    LONG b = __atomic_load_n(&bottom.value, __ATOMIC_RELAXED);
    __atomic_store_n(&slots[(DWORD)b % capacity], id, __ATOMIC_RELAXED);
    __atomic_store_n(&bottom.value, b + 1, __ATOMIC_RELEASE);
}

static BOOL claim(LONG t) {
    return __atomic_compare_exchange_n(&top.value, &t, t + 1, FALSE,
                                        __ATOMIC_SEQ_CST, __ATOMIC_RELAXED);
}

static BOOL pop(DWORD *id) {
    LONG b = __atomic_load_n(&bottom.value, __ATOMIC_RELAXED) - 1;
    __atomic_store_n(&bottom.value, b, __ATOMIC_RELAXED);
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    LONG t = __atomic_load_n(&top.value, __ATOMIC_RELAXED);
    if (t <= b) {
        *id = __atomic_load_n(&slots[(DWORD)b % capacity], __ATOMIC_RELAXED);
        if (t < b) return TRUE;
    }
    // The last entry belongs to whoever advances top first.
    BOOL won = t == b && claim(t);
    __atomic_store_n(&bottom.value, b + 1, __ATOMIC_RELAXED);
    return won;
}

static BOOL steal(DWORD *id) {
    LONG t = __atomic_load_n(&top.value, __ATOMIC_ACQUIRE);
    __atomic_thread_fence(__ATOMIC_SEQ_CST);
    LONG b = __atomic_load_n(&bottom.value, __ATOMIC_ACQUIRE);
    if (t >= b) return FALSE;
    *id = __atomic_load_n(&slots[(DWORD)t % capacity], __ATOMIC_RELAXED);
    return claim(t);
}

static inline __attribute__((always_inline)) void execute(DWORD id) {
    // A zero or stale slot cannot masquerade as a successful execution.
    if (id == 0 || id > jobs) {
        __atomic_store_n(&done.value, 2, __ATOMIC_RELEASE);
        return;
    }
    --id;
    __atomic_fetch_or(&seen[id / 32], 1u << (id % 32), __ATOMIC_RELAXED);
    __atomic_fetch_sub(&remaining.value, 1, __ATOMIC_SEQ_CST);
}

static DWORD WINAPI worker(void *arg) {
    __atomic_fetch_add(&ready.value, 1, __ATOMIC_SEQ_CST);
    if (WaitForSingleObject(start, INFINITE)) return 1;
    DWORD count = 0, id;
    while (!__atomic_load_n(&done.value, __ATOMIC_ACQUIRE)) {
        if (steal(&id)) {
            execute(id);
            ++count;
        } else {
            YieldProcessor();
        }
    }
    stolen[(uintptr_t)arg] = count;
    return 0;
}

DWORD entry(void) {
    HANDLE threads[thieves];
    remaining.value = jobs;
    start = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!start) return 1;
    for (uintptr_t i = 0; i < thieves; ++i) {
        threads[i] = CreateThread(NULL, 0, worker, (void *)i, 0, NULL);
        if (!threads[i]) return 2;
    }
    while (__atomic_load_n(&ready.value, __ATOMIC_ACQUIRE) != thieves)
        SwitchToThread();
    if (!SetEvent(start)) return 3;
    for (DWORD base = 0; base < jobs; base += batch) {
        for (DWORD i = 1; i <= batch; ++i) push(base + i);
        DWORD id;
        while (pop(&id)) execute(id);
        if (__atomic_load_n(&done.value, __ATOMIC_ACQUIRE)) break;
    }
    __atomic_fetch_or(&done.value, 1, __ATOMIC_SEQ_CST);
    if (WaitForMultipleObjects(thieves, threads, TRUE, 30000)) return 4;
    CloseHandle(start);
    DWORD total = 0;
    for (unsigned i = 0; i < thieves; ++i) {
        DWORD status;
        if (!GetExitCodeThread(threads[i], &status) || status) return 5;
        CloseHandle(threads[i]);
        total += stolen[i];
    }
    if (done.value != 1) return 6;
    if (!total) return 7;
    if (top.value != bottom.value) return 8;
    // Exactly jobs completions plus all jobs distinct bits proves uniqueness.
    if (remaining.value) return 9;
    for (unsigned i = 0; i < jobs / 32; ++i)
        if (seen[i] != UINT32_MAX) return 10;
    return 0x51deca;
}
