#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static HANDLE ready, source;
static DWORD owner;
static volatile LONG bits;
static void CALLBACK fired(void *arg, BOOLEAN timeout) {
    if (owner != GetCurrentThreadId() && !!timeout == (arg == &ready)) {
        InterlockedOr(&bits, timeout ? 1 : 2);
        SetEvent(ready);
    }
}
static DWORD WINAPI task(void *arg) {
    if (arg == &bits && GetCurrentThreadId() != owner) {
        InterlockedOr(&bits, 4);
        SetEvent(ready);
    }
    return 0;
}

uint64_t entry(void) {
    owner = GetCurrentThreadId();
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    source = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE queue = CreateTimerQueue(), timer, wait;
    CHECK(ready && source && queue);
    CHECK(CreateTimerQueueTimer(&timer, queue, fired, &ready, 5000, 0, WT_EXECUTEONLYONCE));
    CHECK(ChangeTimerQueueTimer(queue, timer, 2, 0));
    CHECK(WaitForSingleObject(ready, 2000) == WAIT_OBJECT_0 && bits == 1);
    CHECK(DeleteTimerQueueTimer(queue, timer, INVALID_HANDLE_VALUE));
    CHECK(!ChangeTimerQueueTimer(queue, timer, 1, 0) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(DeleteTimerQueueEx(queue, INVALID_HANDLE_VALUE));
    CHECK(RegisterWaitForSingleObject(&wait, source, fired, &source, INFINITE, WT_EXECUTEONLYONCE));
    CHECK(SignalObjectAndWait(source, ready, 2000, FALSE) == WAIT_OBJECT_0 && bits == 3);
    CHECK(UnregisterWaitEx(wait, INVALID_HANDLE_VALUE));
    CHECK(RegisterWaitForSingleObject(&wait, source, fired, &source, INFINITE, 0));
    CHECK(UnregisterWait(wait) && SetEvent(source));
    CHECK(WaitForSingleObject(ready, 1) == WAIT_TIMEOUT);
    CHECK(QueueUserWorkItem(task, (void *)&bits, 0));
    CHECK(WaitForSingleObject(ready, 2000) == WAIT_OBJECT_0 && bits == 7);
    CHECK(!RegisterWaitForSingleObject(&wait, NULL, fired, NULL, 0, 0) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(CloseHandle(source) && CloseHandle(ready));
    return 0x4c504f4c;
}
