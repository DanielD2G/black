#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>

static INIT_ONCE once;
static CONDITION_VARIABLE condition;
static DWORD calls;

static BOOL CALLBACK init(PINIT_ONCE p, void *arg, void **out) {
    ++calls;
    *out = arg;
    return p == &once;
}

uint64_t entry(void) {
    LARGE_INTEGER freq, now, prev;
    FILETIME wall, precise;
    ULONGLONG tick = GetTickCount64();
    if (!QueryPerformanceCounter(&prev)) return 1;
    for (unsigned i = 0; i < 60000; ++i) {
        void *out = NULL;
        BOOL pending = TRUE;
        if (!InitOnceExecuteOnce(&once, init, &calls, &out) || out != &calls) return 2;
        out = NULL;
        if (!InitOnceBeginInitialize(&once, INIT_ONCE_CHECK_ONLY, &pending, &out) ||
            pending || out != &calls) return 3;
        WakeConditionVariable(&condition);
        WakeAllConditionVariable(&condition);
        if (!QueryPerformanceFrequency(&freq) || freq.QuadPart != 1000000000 ||
            !QueryPerformanceCounter(&now) || now.QuadPart < prev.QuadPart) return 4;
        prev = now;
        DWORD lo = GetTickCount(), mm = timeGetTime();
        ULONGLONG next = GetTickCount64();
        if (lo < tick || mm < lo || next < mm) return 5;
        tick = next;
        GetSystemTimeAsFileTime(&wall);
        GetSystemTimePreciseAsFileTime(&precise);
        if (!wall.dwHighDateTime || !precise.dwHighDateTime) return 6;
    }
    return calls == 1 ? 42 : 7;
}
