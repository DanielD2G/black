#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

// Threads that give up their turn all the time, as the spin locks of an engine
// do. They have to see everything that happens to them meanwhile: suspension,
// memory that goes away, a queued call, a timer that starts a callback, their
// own end. And a turn must not cost more because other threads keep Windows
// busy: Black gave it up behind the lock that SetErrorMode needs too.
#define NO_YIELD_PERFORMED 0x40000024
enum { yielders = 4, passes = 2000 };
static volatile LONG stop, busy = 1, turn, called, fired;
static volatile LONG64 count[yielders];
static LONG (WINAPI *yield)(void);
static CONTEXT context;

static uint64_t now(void) {
    LARGE_INTEGER time, second;
    QueryPerformanceCounter(&time);
    QueryPerformanceFrequency(&second);
    return (uint64_t)time.QuadPart * (1000000000 / (uint64_t)second.QuadPart);
}

static DWORD WINAPI hold(void *unused) {
    (void)unused;
    while (busy) SetErrorMode(0);
    return 0;
}

static DWORD WINAPI pass(void *arg) {
    LONG me = (LONG)(uintptr_t)arg;
    for (int i = 0; i < passes; ++i) {
        while (turn % 2 != me) SwitchToThread();
        ++turn;
    }
    return 0;
}

static void WINAPI call(ULONG_PTR value) {
    InterlockedExchangeAdd(&called, (LONG)value);
}

static DWORD WINAPI spin(void *arg) {
    volatile LONG64 *mine = &count[(uintptr_t)arg];
    while (!stop) {
        ++*mine;
        SwitchToThread();
        Sleep(0);
        LONG status = yield();
        if (status && status != NO_YIELD_PERFORMED) ExitProcess(1);
    }
    // Giving up a turn is not a wait that lets queued calls in. This one is.
    LONG before = called;
    if (SleepEx(0, TRUE) != WAIT_IO_COMPLETION || called == before) ExitProcess(2);
    return 0;
}

static void WINAPI fire(void *unused, BOOLEAN timer) {
    (void)unused;
    if (timer) InterlockedIncrement(&fired);
}

static DWORD WINAPI forever(void *unused) {
    (void)unused;
    while (yield) SwitchToThread();
    return 0;
}

// The least time that 16 turns take, of those that fit in 5 ms.
static uint64_t least(BOOL sleep) {
    uint64_t best = ~0ull, from = now(), end = from + 5000000;
    while (from < end) {
        for (int i = 0; i < 16; ++i) {
            if (sleep) Sleep(0);
            else SwitchToThread();
        }
        uint64_t to = now();
        if (to - from < best) best = to - from;
        from = to;
    }
    return best;
}

static HANDLE start(LPTHREAD_START_ROUTINE run, uintptr_t arg) {
    HANDLE thread = CreateThread(NULL, 0, run, (void *)arg, 0, NULL);
    if (!thread) ExitProcess(3);
    return thread;
}

DWORD entry(void) {
    HANDLE threads[yielders], pair[2], timer;
    // The best of each, in turns: other programs share the machine. Sleep(0)
    // gives up a turn as well.
    for (uintptr_t i = 0; i < 2; ++i) pair[i] = start(hold, i);
    uint64_t best[2] = {~0ull, ~0ull};
    for (int i = 0; i < 100; ++i) {
        uint64_t time = least(i & 1);
        if (time < best[i & 1]) best[i & 1] = time;
    }
    busy = 0;
    if (WaitForMultipleObjects(2, pair, TRUE, 20000)) return 5;
    if (best[0] > 4 * best[1]) return 24;
    yield = (void *)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtYieldExecution");
    if (!yield) return 4;

    // The turn goes to and fro while four others give up theirs.
    for (uintptr_t i = 0; i < yielders; ++i) threads[i] = start(spin, i);
    for (uintptr_t i = 0; i < 2; ++i) pair[i] = start(pass, i);
    if (WaitForMultipleObjects(2, pair, TRUE, 60000)) return 6;
    if (turn != 2 * passes) return 7;

    for (int i = 0; i < 100; ++i) {
        int n = i % yielders;
        if (SuspendThread(threads[n]) == (DWORD)-1) return 8;
        context.ContextFlags = CONTEXT_CONTROL;
        // It returns once the thread has stopped.
        if (!GetThreadContext(threads[n], &context) || !context.Rip) return 9;
        LONG64 seen = count[n];
        char *memory = VirtualAlloc(NULL, 65536, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if (!memory) return 10;
        *memory = 1;
        if (!VirtualFree(memory, 0, MEM_RELEASE)) return 11;
        for (int k = 0; k < 10; ++k) SwitchToThread();
        if (count[n] != seen) return 12;
        if (ResumeThread(threads[n]) != 1) return 13;
        for (uint64_t end = now() + 20000000000; count[n] == seen; SwitchToThread())
            if (now() > end) return 14;
    }

    // Only callers that give up their turn are awake.
    if (!CreateTimerQueueTimer(&timer, NULL, fire, NULL, 5, 5, 0)) return 15;
    for (uint64_t end = now() + 20000000000; fired < 20; SwitchToThread())
        if (now() > end) return 16;
    if (!DeleteTimerQueueTimer(NULL, timer, INVALID_HANDLE_VALUE)) return 17;

    for (int i = 0; i < yielders; ++i)
        if (!QueueUserAPC(call, threads[i], 1)) return 18;
    for (int k = 0; k < 200; ++k) SwitchToThread();
    if (called) return 19;
    stop = 1;
    if (WaitForMultipleObjects(yielders, threads, TRUE, 20000)) return 20;
    if (called != yielders) return 21;

    HANDLE last = start(forever, 0);
    DWORD code = 0;
    Sleep(5);
    if (!TerminateThread(last, 77) || WaitForSingleObject(last, 20000)) return 22;
    if (!GetExitCodeThread(last, &code) || code != 77) return 23;
    return 0x5949454c;
}
