#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// Conditions of SRW locks: what they answer, and that they cost about as much
// as those of critical sections while other threads keep Windows busy. Two
// threads hand a turn to each other, once with each kind of lock. Black
// answered these waits behind the lock that SetErrorMode needs too.
enum { section, exclusive, shared, kinds };
static CRITICAL_SECTION critical;
static SRWLOCK lock;
static CONDITION_VARIABLE ready[2];
static volatile LONG stop, turn;
static LONG turns = 1500;

static uint64_t now(void) {
    LARGE_INTEGER time;
    QueryPerformanceCounter(&time);
    return (uint64_t)time.QuadPart;
}

static void enter(int kind) {
    if (kind == section) EnterCriticalSection(&critical);
    else if (kind == exclusive) AcquireSRWLockExclusive(&lock);
    else AcquireSRWLockShared(&lock);
}

static void leave(int kind) {
    if (kind == section) LeaveCriticalSection(&critical);
    else if (kind == exclusive) ReleaseSRWLockExclusive(&lock);
    else ReleaseSRWLockShared(&lock);
}

static BOOL sleep(int kind, CONDITION_VARIABLE *variable, DWORD limit) {
    if (kind == section) return SleepConditionVariableCS(variable, &critical, limit);
    return SleepConditionVariableSRW(variable, &lock, limit,
                                     kind == shared ? CONDITION_VARIABLE_LOCKMODE_SHARED : 0);
}

static DWORD WINAPI busy(void *unused) {
    (void)unused;
    while (!stop) SetErrorMode(0);
    return 0;
}

static volatile LONG kind;
static DWORD WINAPI player(void *arg) {
    LONG me = (LONG)(uintptr_t)arg;
    enter(kind);
    for (LONG i = 0; i < turns; ++i) {
        while (turn % 2 != me) {
            if (!sleep(kind, &ready[me], 20000)) ExitProcess(16 + (UINT)kind);
        }
        // Readers do not keep each other out, and a change that comes between
        // the look of the other one and its wait would be lost.
        if (kind == shared) {
            leave(shared);
            enter(exclusive);
        }
        ++turn;
        WakeConditionVariable(&ready[!me]);
        if (kind == shared) {
            leave(exclusive);
            enter(shared);
        }
    }
    leave(kind);
    return 0;
}

static uint64_t play(int which) {
    HANDLE threads[2];
    kind = which;
    turn = 0;
    uint64_t start = now();
    for (uintptr_t i = 0; i < 2; ++i) {
        threads[i] = CreateThread(NULL, 0, player, (void *)i, 0, NULL);
        if (!threads[i]) ExitProcess(1);
    }
    if (WaitForMultipleObjects(2, threads, TRUE, 60000)) ExitProcess(2);
    uint64_t spent = now() - start;
    for (int i = 0; i < 2; ++i) CloseHandle(threads[i]);
    if (turn != 2 * turns) ExitProcess(3);
    return spent;
}

static DWORD WINAPI signaller(void *arg) {
    // Free only while the other thread waits.
    AcquireSRWLockExclusive(&lock);
    if (arg) WakeAllConditionVariable(&ready[0]);
    else WakeConditionVariable(&ready[0]);
    turn = 77;
    ReleaseSRWLockExclusive(&lock);
    return 0;
}

static DWORD answers(int which) {
    enter(which);
    // Nobody signals: 0 and ERROR_TIMEOUT, with the lock taken again.
    for (DWORD limit = 0; limit < 3; ++limit) {
        if (sleep(which, &ready[0], limit) || GetLastError() != ERROR_TIMEOUT) return 32;
        if (TryAcquireSRWLockExclusive(&lock)) return 33;
        BOOL reader = TryAcquireSRWLockShared(&lock);
        if (reader != (which == shared)) return 34;
        if (reader) ReleaseSRWLockShared(&lock);
        SetLastError(0);
    }
    for (uintptr_t all = 0; all < 2; ++all) {
        turn = 0;
        HANDLE other = CreateThread(NULL, 0, signaller, (void *)all, 0, NULL);
        while (turn != 77) {
            if (!sleep(which, &ready[0], 20000)) return 35;
        }
        if (TryAcquireSRWLockExclusive(&lock)) return 36;
        if (WaitForSingleObject(other, 20000)) return 37;
        CloseHandle(other);
    }
    leave(which);
    if (!TryAcquireSRWLockExclusive(&lock)) return 38;
    ReleaseSRWLockExclusive(&lock);
    return 0;
}

DWORD entry(void) {
    HANDLE other[2];
    InitializeCriticalSection(&critical);
    for (int i = 0; i < 2; ++i) other[i] = CreateThread(NULL, 0, busy, NULL, 0, NULL);
    for (int round = 0; round < 20; ++round) {
        for (int which = exclusive; which < kinds; ++which) {
            DWORD bad = answers(which);
            if (bad) return bad;
        }
    }
    // The best of each, in turns: other programs share the machine.
    uint64_t best[kinds] = {~0ull, ~0ull, ~0ull};
    for (int round = 0; round < 5; ++round) {
        for (int which = 0; which < kinds; ++which) {
            uint64_t spent = play(which);
            if (spent < best[which]) best[which] = spent;
        }
    }
    stop = 1;
    if (WaitForMultipleObjects(2, other, TRUE, 20000)) return 4;
#ifdef TIMES
    return (DWORD)(best[TIMES] / (2 * turns));
#endif
    for (int which = exclusive; which < kinds; ++which) {
        if (best[which] > 3 * best[section]) return 64 + (DWORD)which;
    }
    return 0x434f4e44;
}
