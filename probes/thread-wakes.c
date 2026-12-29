#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// Two producers signal every item once, by itself or with a broadcast, and
// then meet and wait until all items are taken. Nobody signals again, so one
// lost wake stops them. The consumers sleep on conditions of critical sections,
// on one of an SRW lock and on an address, some with a limit, while another
// thread suspends and resumes them.
enum { kinds = 4, each = 4, consumers = kinds * each, meetings = 4000 };
static CRITICAL_SECTION section[2];
static SRWLOCK srw;
static CONDITION_VARIABLE ready[3];
static volatile LONG items[kinds], pushed[kinds], taken[kinds], word, stop, turn;
static HANDLE threads[consumers], gates[2];

static uint32_t next(uint64_t *x) {
    *x = *x * 6364136223846793005ull + 1442695040888963407ull;
    return (uint32_t)(*x >> 33);
}

static uint64_t now(void) {
    LARGE_INTEGER time, second;
    QueryPerformanceCounter(&time);
    QueryPerformanceFrequency(&second);
    return (uint64_t)time.QuadPart * 1000 / (uint64_t)(second.QuadPart / 1000);
}

static void work(uint32_t us) {
    for (uint64_t end = now() + us; now() < end;) YieldProcessor();
}

static void enter(int kind) {
    if (kind == 2) AcquireSRWLockExclusive(&srw);
    else EnterCriticalSection(&section[kind]);
}

static void leave(int kind) {
    if (kind == 2) ReleaseSRWLockExclusive(&srw);
    else LeaveCriticalSection(&section[kind]);
}

static BOOL take(int kind, DWORD limit) {
    if (kind == 3) {
        for (LONG n = word; n > 0; n = word) {
            if (InterlockedCompareExchange(&word, n - 1, n) == n) return TRUE;
        }
        LONG none = 0;
        if (!WaitOnAddress(&word, &none, 4, limit) && GetLastError() != ERROR_TIMEOUT) ExitProcess(1);
        return FALSE;
    }
    enter(kind);
    if (!items[kind] && !stop) {
        BOOL done = kind == 2 ? SleepConditionVariableSRW(&ready[2], &srw, limit, 0)
                              : SleepConditionVariableCS(&ready[kind], &section[kind], limit);
        if (!done && GetLastError() != ERROR_TIMEOUT) ExitProcess(2);
    }
    BOOL found = items[kind] != 0;
    if (found) --items[kind];
    leave(kind);
    return found;
}

static DWORD WINAPI consume(void *arg) {
    uintptr_t id = (uintptr_t)arg;
    int kind = (int)id / each;
    uint64_t x = 1000 + id;
    while (!stop) {
        if (!take(kind, next(&x) % 4 ? INFINITE : 1 + next(&x) % 3)) continue;
        if (next(&x) % 8 == 0) work(next(&x) % 20);
        InterlockedIncrement(&taken[kind]);
    }
    return 0;
}

static DWORD WINAPI suspend(void *arg) {
    uint64_t x = (uintptr_t)arg;
    while (!stop) {
        HANDLE thread = threads[next(&x) % consumers];
        if (SuspendThread(thread) == (DWORD)-1) ExitProcess(3);
        work(next(&x) % 60);
        ResumeThread(thread);
        Sleep(next(&x) % 2);
    }
    return 0;
}

static void push(uint64_t *x) {
    int kind = next(x) % kinds, n = 1 + next(x) % 3;
    BOOL all = next(x) % 4 == 0, inside = next(x) & 1;
    InterlockedExchangeAdd(&pushed[kind], n);
    if (kind == 3) {
        InterlockedExchangeAdd(&word, n);
        if (all) WakeByAddressAll((void *)&word);
        else while (n--) WakeByAddressSingle((void *)&word);
        return;
    }
    enter(kind);
    items[kind] += n;
    if (!inside) leave(kind);
    if (all) WakeAllConditionVariable(&ready[kind]);
    else while (n--) WakeConditionVariable(&ready[kind]);
    if (inside) leave(kind);
}

static DWORD WINAPI produce(void *arg) {
    uintptr_t me = (uintptr_t)arg;
    uint64_t x = 31 + me;
    for (unsigned i = 0; i < meetings; ++i) {
        for (unsigned n = 1 + next(&x) % 6; n--;) {
            push(&x);
            if (next(&x) % 4 == 0) work(next(&x) % 30);
        }
        // The first one to come sleeps, and the second watches the consumers.
        if (InterlockedIncrement(&turn) % 2) {
            if (WaitForSingleObject(gates[me], 10000)) ExitProcess(4);
            continue;
        }
        uint64_t end = now() + 5000000;
        for (int kind = 0; kind < kinds; ++kind) {
            while (taken[kind] != pushed[kind]) {
                if (now() > end) ExitProcess(16 + (UINT)kind);
                YieldProcessor();
            }
        }
        SetEvent(gates[!me]);
    }
    return 0;
}

DWORD entry(void) {
    HANDLE producers[2];
    for (int i = 0; i < 2; ++i) {
        InitializeCriticalSection(&section[i]);
        gates[i] = CreateEventW(NULL, FALSE, FALSE, NULL);
    }
    for (uintptr_t i = 0; i < consumers; ++i) {
        threads[i] = CreateThread(NULL, 0, consume, (void *)i, 0, NULL);
        if (!threads[i]) return 5;
    }
    HANDLE other = CreateThread(NULL, 0, suspend, (void *)77, 0, NULL);
    for (uintptr_t i = 0; i < 2; ++i) producers[i] = CreateThread(NULL, 0, produce, (void *)i, 0, NULL);
    if (WaitForMultipleObjects(2, producers, TRUE, 60000)) return 6;
    stop = 1;
    if (WaitForSingleObject(other, 5000)) return 7;
    for (int i = 0; i < 3; ++i) {
        enter(i);
        WakeAllConditionVariable(&ready[i]);
        leave(i);
    }
    InterlockedExchange(&word, consumers);
    WakeByAddressAll((void *)&word);
    if (WaitForMultipleObjects(consumers, threads, TRUE, 5000)) return 8;
    return 0x57414b45;
}
