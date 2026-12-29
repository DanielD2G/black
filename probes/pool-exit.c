#define _WIN32_WINNT 0x0601
#include <stdint.h>
#include <windows.h>

enum { MAIN_CODE = 0x54580001, CHILD_CODE = 0x54580002, LIMIT_MS = 2000 };
static HANDLE owner, ready;

static void CALLBACK unexpected(PTP_CALLBACK_INSTANCE instance, void *context,
                                PTP_WAIT wait, TP_WAIT_RESULT result) {
    (void)instance;
    (void)context;
    (void)wait;
    (void)result;
    ExitProcess(3);
}

static DWORD WINAPI child(void *context) {
    return context == &owner ? CHILD_CODE : 4;
}

static void CALLBACK worker(PTP_CALLBACK_INSTANCE instance, void *context) {
    DWORD code;
    if (!instance || context != &ready || !SetEvent(ready) ||
        WaitForSingleObject(owner, LIMIT_MS) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(owner, &code) || code != MAIN_CODE)
        ExitProcess(5);
    HANDLE thread = CreateThread(NULL, 0, child, &owner, 0, NULL);
    if (!thread || WaitForSingleObject(thread, LIMIT_MS) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(thread, &code) || code != CHILD_CODE)
        ExitProcess(6);
    CloseHandle(thread);
    CloseHandle(owner);
    CloseHandle(ready);
}

uint64_t entry(void) {
    owner = OpenThread(SYNCHRONIZE | THREAD_QUERY_INFORMATION, FALSE, GetCurrentThreadId());
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE quiet = CreateEventW(NULL, FALSE, FALSE, NULL);
    PTP_WAIT watch = CreateThreadpoolWait(unexpected, NULL, NULL);
    if (!owner || !ready || !quiet || !watch)
        return 1;
    // Keep an unsignalled registration alive past both user thread exits.
    SetThreadpoolWait(watch, quiet, NULL);
    if (!TrySubmitThreadpoolCallback(worker, &ready, NULL) ||
        WaitForSingleObject(ready, LIMIT_MS) != WAIT_OBJECT_0)
        return 2;
    ExitThread(MAIN_CODE);
}
