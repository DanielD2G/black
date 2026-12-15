#define _WIN32_WINNT 0x0601
#include <stddef.h>
#include <stdint.h>
#include <windows.h>

_Static_assert(sizeof(TP_CALLBACK_ENVIRON) == 72 && offsetof(TP_CALLBACK_ENVIRON, Pool) == 8 &&
                   offsetof(TP_CALLBACK_ENVIRON, CallbackPriority) == 60 &&
                   offsetof(TP_CALLBACK_ENVIRON, Size) == 64,
               "x64 TP_CALLBACK_ENVIRON_V3");

enum { BURST = 32, TIMEOUT_MS = 5000 };
static HANDLE entered, proceed;
static PTP_WORK blocker, work;
static DWORD owner;
static volatile DWORD worker, blocked, simple, completed, failure;

static void hold_worker(void) {
    if (!SetEvent(entered) || WaitForSingleObject(proceed, TIMEOUT_MS) != WAIT_OBJECT_0)
        failure = 1;
}

static void CALLBACK block(PTP_CALLBACK_INSTANCE instance, void *context, PTP_WORK submitted) {
    DWORD tid = GetCurrentThreadId();
    if (!instance || context != &blocker || submitted != blocker || !tid || tid == owner)
        failure = 2;
    worker = tid;
    hold_worker();
    ++blocked;
}

static void CALLBACK single(PTP_CALLBACK_INSTANCE instance, void *context) {
    if (!instance || context != &entered || GetCurrentThreadId() != worker)
        failure = 3;
    hold_worker();
    ++simple;
}

static void CALLBACK count(PTP_CALLBACK_INSTANCE instance, void *context, PTP_WORK submitted) {
    if (!instance || context != &work || submitted != work || GetCurrentThreadId() != worker ||
        blocked != 1 || simple != 1)
        failure = 4;
    ++completed;
}

uint64_t entry(void) {
    PTP_POOL pool = CreateThreadpool(NULL);
    if (!pool)
        return 1;
    SetThreadpoolThreadMaximum(pool, 1);
    if (!SetThreadpoolThreadMinimum(pool, 1))
        return 2;
    TP_CALLBACK_ENVIRON env;
    InitializeThreadpoolEnvironment(&env);
    SetThreadpoolCallbackPool(&env, pool);
    owner = GetCurrentThreadId();
    entered = CreateEventW(NULL, FALSE, FALSE, NULL);
    proceed = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!entered || !proceed)
        return 3;
    blocker = CreateThreadpoolWork(block, &blocker, &env);
    work = CreateThreadpoolWork(count, &work, &env);
    if (!blocker || !work || blocker == work)
        return 4;

    // Keep the only worker busy so all callbacks on the other work object are cancellable.
    SubmitThreadpoolWork(blocker);
    if (WaitForSingleObject(entered, TIMEOUT_MS) != WAIT_OBJECT_0 || !worker || worker == owner || failure)
        return 5;
    for (UINT i = 0; i < 8; ++i)
        SubmitThreadpoolWork(work);
    WaitForThreadpoolWorkCallbacks(work, TRUE);
    if (completed || blocked || failure || !SetEvent(proceed))
        return 6;
    WaitForThreadpoolWorkCallbacks(blocker, FALSE);
    WaitForThreadpoolWorkCallbacks(work, FALSE);
    if (blocked != 1 || completed || failure)
        return 7;
    CloseThreadpoolWork(blocker);

    // A simple callback on the same pool gates a fresh burst on the previously cancelled object.
    if (!TrySubmitThreadpoolCallback(single, &entered, &env) ||
        WaitForSingleObject(entered, TIMEOUT_MS) != WAIT_OBJECT_0 || failure)
        return 8;
    for (UINT i = 0; i < BURST; ++i)
        SubmitThreadpoolWork(work);
    if (completed || simple || !SetEvent(proceed))
        return 9;
    WaitForThreadpoolWorkCallbacks(work, FALSE);
    if (simple != 1 || completed != BURST || failure || GetCurrentThreadId() != owner)
        return 10;
    CloseThreadpoolWork(work);
    DestroyThreadpoolEnvironment(&env);
    CloseThreadpool(pool);
    if (!CloseHandle(entered) || !CloseHandle(proceed))
        return 11;
    return 0x54500000 | (blocked + simple + completed);
}
