#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

static HANDLE port, ready;
static volatile DWORD calls, last_thread;

static VOID CALLBACK record(ULONG_PTR digit) {
    last_thread = GetCurrentThreadId();
    calls = calls * 10 + (DWORD)digit;
    SwitchToThread();
    SetLastError(ERROR_BUSY);
}

static VOID CALLBACK timer_apc(void *arg, DWORD low, DWORD high) {
    (void)low;
    (void)high;
    record((ULONG_PTR)arg);
}

static BOOL interrupted(DWORD timeout) {
    OVERLAPPED_ENTRY entry;
    entry.lpCompletionKey = 0x1234;
    ULONG removed = 0xdeadbeef;
    return !GetQueuedCompletionStatusEx(port, &entry, 1, &removed, timeout, TRUE) &&
           GetLastError() == WAIT_IO_COMPLETION && !removed && entry.lpCompletionKey == 0x1234;
}

static DWORD WINAPI worker(void *arg) {
    (void)arg;
    if (!SetEvent(ready) || !interrupted(2000))
        return 1;
    return calls != 1234 || last_thread != GetCurrentThreadId() || SleepEx(0, TRUE);
}

uint64_t entry(void) {
    OVERLAPPED_ENTRY item;
    ULONG removed;
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    if (!port || !QueueUserAPC(record, GetCurrentThread(), 1) ||
        !QueueUserAPC(record, GetCurrentThread(), 2))
        return 1;
    if (GetQueuedCompletionStatusEx(port, &item, 1, &removed, 0, FALSE) ||
        GetLastError() != WAIT_TIMEOUT || removed || calls)
        return 2;
    if (!interrupted(0) || calls != 12 || last_thread != GetCurrentThreadId() || SleepEx(0, TRUE))
        return 3;
    if (!QueueUserAPC(record, GetCurrentThread(), 3) ||
        !PostQueuedCompletionStatus(port, 11, 22, NULL) ||
        !GetQueuedCompletionStatusEx(port, &item, 1, &removed, 0, TRUE) ||
        removed != 1 || item.lpCompletionKey != 22 || item.dwNumberOfBytesTransferred != 11 ||
        calls != 12 || !interrupted(0) || calls != 123)
        return 4;

    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    DWORD tid, code;
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, &tid);
    if (!ready || !thread || WaitForSingleObject(ready, 2000) != WAIT_OBJECT_0 ||
        !QueueUserAPC(record, thread, 4) || WaitForSingleObject(thread, 3000) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(thread, &code) || code || last_thread != tid ||
        !CloseHandle(thread) || !CloseHandle(ready))
        return 5;

    HANDLE timer = CreateWaitableTimerW(NULL, FALSE, NULL);
    LARGE_INTEGER due = {.QuadPart = -30000};
    if (!timer || !SetWaitableTimer(timer, &due, 0, timer_apc, (void *)5, FALSE) ||
        !interrupted(2000) || calls != 12345 || last_thread != GetCurrentThreadId() ||
        !CloseHandle(timer))
        return 6;
    if (!PostQueuedCompletionStatus(port, 33, 44, NULL) ||
        !GetQueuedCompletionStatusEx(port, &item, 1, &removed, 0, TRUE) ||
        removed != 1 || item.lpCompletionKey != 44 || item.dwNumberOfBytesTransferred != 33 ||
        !CloseHandle(port))
        return 7;
    return 0x494f4150;
}
