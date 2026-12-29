#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// What it costs to stop the program while SLEEPERS threads sleep. Giving
// memory back stops it. The sleepers wait for a condition that a signal
// reaches before each round, so that they are where a wait begins and not
// where an earlier stop left them. Exit code: ns for each stop of a round.
//   0  a condition of an SRW lock
//   1  a condition of a critical section
//   2  Sleep(INFINITE), the price of a stop alone
// STOPS is how many stops come one after another in a round.
#ifndef SLEEPERS
#define SLEEPERS 32
#endif
#ifndef STOPS
#define STOPS 1
#endif
enum { rounds = 200 };
#if CASE == 1
static CRITICAL_SECTION lock;
#define enter() EnterCriticalSection(&lock)
#define leave() LeaveCriticalSection(&lock)
#define wait() SleepConditionVariableCS(&ready, &lock, INFINITE)
#else
static SRWLOCK lock;
#define enter() AcquireSRWLockExclusive(&lock)
#define leave() ReleaseSRWLockExclusive(&lock)
#define wait() SleepConditionVariableSRW(&ready, &lock, INFINITE, 0)
#endif
static CONDITION_VARIABLE ready;
static LONG turn, awake;

static DWORD WINAPI sleeper(void *unused) {
    (void)unused;
#if CASE == 2
    InterlockedIncrement(&awake);
    Sleep(INFINITE);
#endif
    LONG seen = 0;
    enter();
    while (seen != rounds) {
        ++awake;
        while (turn == seen) wait();
        seen = turn;
    }
    leave();
    return 0;
}

static LONG look(LONG step) {
    enter();
    LONG n = awake;
    if (step) awake = 0;
    turn += step;
    leave();
    return n;
}

DWORD entry(void) {
    LARGE_INTEGER f, a, b;
    uint64_t spent = 0;
#if CASE == 1
    InitializeCriticalSection(&lock);
#endif
    QueryPerformanceFrequency(&f);
    for (int i = 0; i < SLEEPERS; ++i) CloseHandle(CreateThread(NULL, 0, sleeper, NULL, 0, NULL));
    for (int i = 0; i < rounds; ++i) {
        while (look(0) != SLEEPERS) Sleep(1);
        // The last one is still on its way to sleep.
        Sleep(2);
        for (int n = 0; n < STOPS; ++n) {
            char *p = VirtualAlloc(NULL, 65536, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
            if (!p) return 0xdead;
            *p = 1;
            QueryPerformanceCounter(&a);
            VirtualFree(p, 0, MEM_RELEASE);
            QueryPerformanceCounter(&b);
            spent += (uint64_t)(b.QuadPart - a.QuadPart);
        }
#if CASE != 2
        look(1);
        WakeAllConditionVariable(&ready);
#endif
    }
    ExitProcess((UINT)(spent * 1000000 / (uint64_t)f.QuadPart * 1000 / (rounds * STOPS)));
}
