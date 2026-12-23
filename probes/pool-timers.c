#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static HANDLE ready;
static DWORD owner;
static PTP_TIMER timer;
static volatile LONG count;
static void CALLBACK tick(PTP_CALLBACK_INSTANCE instance, void *arg, PTP_TIMER current) {
    if (arg != &timer || current != timer || owner == GetCurrentThreadId() ||
        !CallbackMayRunLong(instance)) return;
    FreeLibraryWhenCallbackReturns(instance, GetModuleHandleW(L"kernel32.dll"));
    SetEventWhenCallbackReturns(instance, ready);
    InterlockedIncrement(&count);
}

uint64_t entry(void) {
    owner = GetCurrentThreadId();
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    CHECK(ready && !CreateThreadpoolTimer(NULL, NULL, NULL) && GetLastError() == ERROR_INVALID_PARAMETER);
    timer = CreateThreadpoolTimer(tick, &timer, NULL);
    CHECK(timer && !IsThreadpoolTimerSet(timer));
    FILETIME due = {(DWORD)-50000000, MAXDWORD};
    SetThreadpoolTimer(timer, &due, 0, 0);
    CHECK(IsThreadpoolTimerSet(timer));
    SetThreadpoolTimer(timer, NULL, 0, 0);
    CHECK(!IsThreadpoolTimerSet(timer) && WaitForSingleObject(ready, 1) == WAIT_TIMEOUT);
    due.dwLowDateTime = (DWORD)-20000;
    SetThreadpoolTimer(timer, &due, 3, 0);
    CHECK(WaitForSingleObject(ready, 2000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(ready, 2000) == WAIT_OBJECT_0);
    SetThreadpoolTimer(timer, NULL, 0, 0);
    WaitForThreadpoolTimerCallbacks(timer, TRUE);
    CHECK(count >= 2 && !IsThreadpoolTimerSet(timer));
    CloseThreadpoolTimer(timer);
    CHECK(CloseHandle(ready));
    return 0x54504d52;
}
