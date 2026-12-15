#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

static HANDLE timer, idle, ready;
static volatile DWORD calls, thread_id;
static volatile uint64_t fired;

static VOID CALLBACK record(void *arg, DWORD low, DWORD high) {
    thread_id = GetCurrentThreadId();
    fired = ((uint64_t)high << 32) | low;
    calls = 10 * calls + (DWORD)(uintptr_t)arg;
}

static VOID CALLBACK user(ULONG_PTR arg) {
    calls = 10 * calls + (DWORD)arg;
}

static DWORD WINAPI worker(void *arg) {
    LARGE_INTEGER delay = {.QuadPart = -30000};
    if (!SetWaitableTimerEx(timer, &delay, 0, record, arg, NULL, 0) || !SetEvent(ready))
        return 1;
    if (WaitForMultipleObjectsEx(1, &idle, FALSE, INFINITE, TRUE) != WAIT_IO_COMPLETION ||
        thread_id != GetCurrentThreadId() || calls != 1234)
        return 2;
    return 0;
}

uint64_t entry(void) {
    LARGE_INTEGER now = {.QuadPart = 0}, later = {.QuadPart = -30000};
    LARGE_INTEGER future = {.QuadPart = -600000000};
    timer = CreateWaitableTimerW(NULL, FALSE, L"TimerAPC");
    HANDLE alias = OpenWaitableTimerW(TIMER_MODIFY_STATE, FALSE, L"TimerAPC");
    idle = CreateEventW(NULL, FALSE, FALSE, NULL);
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!timer || !alias || !idle || !ready)
        return 1;
    if (!SetWaitableTimer(timer, &later, 0, record, (void *)1, FALSE) ||
        SleepEx(INFINITE, TRUE) != WAIT_IO_COMPLETION || calls != 1 ||
        thread_id != GetCurrentThreadId() || !(fired >> 32) ||
        WaitForSingleObject(timer, 0) != WAIT_OBJECT_0 || SleepEx(0, TRUE))
        return 2;
    if (!SetWaitableTimer(timer, &now, 0, record, (void *)9, FALSE) ||
        WaitForSingleObject(timer, INFINITE) != WAIT_OBJECT_0 || SleepEx(0, FALSE) ||
        !CancelWaitableTimer(alias) || SleepEx(0, TRUE) || calls != 1)
        return 3;
    if (!SetWaitableTimer(timer, &future, 0, record, (void *)9, FALSE) ||
        !QueueUserAPC(user, GetCurrentThread(), 2) ||
        !SetWaitableTimerEx(alias, &now, 0, record, (void *)3, NULL, 0) ||
        WaitForSingleObjectEx(idle, 2000, TRUE) != WAIT_IO_COMPLETION ||
        calls != 123 || SleepEx(0, TRUE))
        return 4;
    if (WaitForSingleObject(timer, 0) != WAIT_OBJECT_0 ||
        WaitForSingleObject(alias, 0) != WAIT_FAILED || GetLastError() != ERROR_ACCESS_DENIED)
        return 5;
    DWORD tid, code;
    HANDLE thread = CreateThread(NULL, 0, worker, (void *)4, 0, &tid);
    if (!thread || WaitForSingleObject(ready, 2000) != WAIT_OBJECT_0 ||
        WaitForSingleObjectEx(thread, 2000, TRUE) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(thread, &code) || code || calls != 1234 ||
        tid != thread_id || SleepEx(0, TRUE))
        return 6;
    if (!CloseHandle(thread) || !CloseHandle(idle) || !CloseHandle(ready) ||
        !CloseHandle(alias) || !CloseHandle(timer))
        return 7;
    return 0x54415043;
}
