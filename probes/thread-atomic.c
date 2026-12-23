#define WIN32_LEAN_AND_MEAN
#include <windows.h>
enum { workers = 4, rounds = 10000 };
static volatile LONG increments, exchanges;
static LONG protected_count;
static CRITICAL_SECTION cs;
static HANDLE start;

static DWORD WINAPI run(void *unused) {
    (void)unused;
    if (WaitForSingleObject(start, 10000)) return 1;
    for (unsigned i = 0; i < rounds; ++i) {
        __asm__ volatile("lock incl %0" : "+m"(increments) :: "cc", "memory");
        LONG n;
        do n = exchanges;
        while (InterlockedCompareExchange(&exchanges, n + 1, n) != n);
        EnterCriticalSection(&cs);
        ++protected_count;
        LeaveCriticalSection(&cs);
    }
    return 0;
}

DWORD entry(void) {
    HANDLE jobs[workers];
    InitializeCriticalSection(&cs);
    start = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!start) return 1;
    for (int i = 0; i < workers; ++i)
        if (!(jobs[i] = CreateThread(NULL, 0, run, NULL, 0, NULL))) return 2;
    if (!SetEvent(start) || WaitForMultipleObjects(workers, jobs, TRUE, 30000)) return 3;
    for (int i = 0; i < workers; ++i) CloseHandle(jobs[i]);
    CloseHandle(start);
    DeleteCriticalSection(&cs);
    if (increments != workers * rounds) return 4;
    if (exchanges != workers * rounds) return 5;
    return protected_count == workers * rounds ? protected_count : 6;
}
