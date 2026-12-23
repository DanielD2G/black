#define WIN32_LEAN_AND_MEAN
#include <windows.h>
static HANDLE ready, available;
static CRITICAL_SECTION cs;
static CONDITION_VARIABLE empty;
static DWORD item, sum;
enum { rounds = 2048 };

static DWORD WINAPI consume(void *arg) {
    (void)arg;
    if (!SetEvent(ready)) return 1;
    for (unsigned i = 1; i <= rounds; ++i) {
        if (WaitForSingleObject(available, 5000)) return 2;
        EnterCriticalSection(&cs);
        DWORD n = item;
        item = 0;
        WakeConditionVariable(&empty);
        LeaveCriticalSection(&cs);
        if (n != i) return 3;
        sum += n;
    }
    return 0;
}

DWORD entry(void) {
    InitializeCriticalSection(&cs);
    InitializeConditionVariable(&empty);
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    available = CreateSemaphoreW(NULL, 0, 1, NULL);
    if (!ready || !available) return 1;
    HANDLE thread = CreateThread(NULL, 0, consume, NULL, 0, NULL);
    if (!thread || WaitForSingleObject(ready, 5000)) return 2;
    for (unsigned i = 1; i <= rounds; ++i) {
        EnterCriticalSection(&cs);
        while (item)
            if (!SleepConditionVariableCS(&empty, &cs, 5000)) return 3;
        item = i;
        LeaveCriticalSection(&cs);
        if (!ReleaseSemaphore(available, 1, NULL)) return 4;
    }
    if (WaitForSingleObject(thread, 5000)) return 5;
    CloseHandle(thread);
    CloseHandle(ready);
    CloseHandle(available);
    DeleteCriticalSection(&cs);
    return sum == rounds * (rounds + 1) / 2 ? sum : 6;
}
