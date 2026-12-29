#define _WIN32_WINNT 0x0601
#include <stdint.h>
#include <windows.h>

enum { LIMIT_MS = 2000, QUIET_MS = 12, RELATIVE_MS = 30 };
static HANDLE source, entered;
static PTP_WAIT watch;
static DWORD owner;
static volatile DWORD calls, completed, failed;

static void CALLBACK receive(PTP_CALLBACK_INSTANCE instance, void *context,
                             PTP_WAIT wait, TP_WAIT_RESULT result) {
    DWORD tid = GetCurrentThreadId();
    DWORD n = ++calls;
    if (!instance || context != &source || wait != watch || !tid || tid == owner ||
        result != (n == 3 ? WAIT_TIMEOUT : WAIT_OBJECT_0))
        failed = 1;
    if (!SetEvent(entered))
        failed = 2;
    if (n == 1)
        Sleep(3);
    ++completed;
}

static BOOL observe(DWORD n) {
    if (WaitForSingleObject(entered, LIMIT_MS) != WAIT_OBJECT_0)
        return FALSE;
    WaitForThreadpoolWaitCallbacks(watch, FALSE);
    return !failed && calls == n && completed == n &&
           WaitForSingleObject(source, 0) == WAIT_TIMEOUT;
}

uint64_t entry(void) {
    PTP_POOL pool = CreateThreadpool(NULL);
    if (!pool)
        return 1;
    SetThreadpoolThreadMaximum(pool, 1);
    TP_CALLBACK_ENVIRON env;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, pool);
    owner = GetCurrentThreadId();
    source = CreateEventW(NULL, FALSE, FALSE, NULL);
    entered = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!source || !entered)
        return 2;
    watch = CreateThreadpoolWait(receive, &source, &env);
    if (!watch)
        return 3;

    // Disarming must leave a later signal intact until a new registration consumes it.
    SetThreadpoolWait(watch, source, NULL);
    SetThreadpoolWait(watch, NULL, NULL);
    WaitForThreadpoolWaitCallbacks(watch, TRUE);
    if (!SetEvent(source) || WaitForSingleObject(entered, QUIET_MS) != WAIT_TIMEOUT || calls)
        return 4;
    SetThreadpoolWait(watch, source, NULL);
    if (!observe(1))
        return 5;

    // A successful wait is one-shot even if the event is signalled again.
    if (!SetEvent(source) || WaitForSingleObject(entered, QUIET_MS) != WAIT_TIMEOUT ||
        WaitForSingleObject(source, 0) != WAIT_OBJECT_0 || calls != 1)
        return 6;
    SetThreadpoolWait(watch, source, NULL);
    if (!SetEvent(source) || !observe(2))
        return 7;

    FILETIME due = {(DWORD)(-RELATIVE_MS * 10000), MAXDWORD};
    ULONGLONG start = GetTickCount64();
    SetThreadpoolWait(watch, source, &due);
    if (!observe(3) || GetTickCount64() - start < RELATIVE_MS / 3)
        return 8;
    SetThreadpoolWait(watch, source, NULL);
    if (!SetEvent(source) || !observe(4))
        return 9;

    SetThreadpoolWait(watch, NULL, NULL);
    WaitForThreadpoolWaitCallbacks(watch, TRUE);
    CloseThreadpoolWait(watch);
    DestroyThreadpoolEnvironment(&env);
    CloseThreadpool(pool);
    if (!CloseHandle(source) || !CloseHandle(entered) || GetCurrentThreadId() != owner)
        return 10;
    return 0x54570000 | completed;
}
