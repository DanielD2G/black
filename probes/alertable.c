#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

static volatile DWORD order, thread_id;
static HANDLE ready, idle;

static VOID CALLBACK record(ULONG_PTR n) {
    thread_id = GetCurrentThreadId();
    order = 10 * order + (DWORD)n;
    if (n == 1)
        Sleep(1);
}

static DWORD WINAPI worker(void *p) {
    if (p != &order || !SetEvent(ready))
        return 1;
    if (WaitForSingleObjectEx(idle, 3000, TRUE) != WAIT_IO_COMPLETION ||
        thread_id != GetCurrentThreadId() || order != 123)
        return 2;
    order = 1234;
    return 0;
}

uint64_t entry(void) {
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    idle = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!ready || !idle || QueueUserAPC(record, idle, 4))
        return 1;
    if (!QueueUserAPC(record, GetCurrentThread(), 1) ||
        !QueueUserAPC(record, GetCurrentThread(), 2))
        return 2;
    if (SleepEx(0, FALSE) || order || SleepEx(0, TRUE) != WAIT_IO_COMPLETION ||
        order != 12 || thread_id != GetCurrentThreadId() || SleepEx(0, TRUE))
        return 3;
    DWORD tid;
    HANDLE thread = CreateThread(NULL, 0, worker, (void *)&order, 0, &tid);
    if (!thread || WaitForSingleObject(ready, 2000) != WAIT_OBJECT_0 ||
        !QueueUserAPC(record, thread, 3) ||
        WaitForSingleObject(thread, 4000) != WAIT_OBJECT_0 || thread_id != tid || order != 1234)
        return 4;
    if (QueueUserAPC(record, thread, 5) || !CloseHandle(thread) ||
        !CloseHandle(ready) || !CloseHandle(idle))
        return 5;
    return 0x41504300 | (order & 255);
}
