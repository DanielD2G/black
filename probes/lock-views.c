#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

static CONDITION_VARIABLE condition;
static CRITICAL_SECTION *sections;
static SRWLOCK *exclusive;
static volatile LONG ready;
static unsigned done, counts[3];

static DWORD WINAPI wait_for_exit(void *arg) {
    (void)arg;
    EnterCriticalSection(sections);
    InterlockedExchange(&ready, 1);
    while (!done)
        if (!SleepConditionVariableCS(&condition, sections, INFINITE))
            return 1;
    LeaveCriticalSection(sections);
    return 0;
}

static DWORD WINAPI update(void *arg) {
    uintptr_t i = (uintptr_t)arg;
    for (unsigned n = 0; n < 60000; ++n) {
        if (i == 2) {
            AcquireSRWLockExclusive(exclusive);
            ++counts[i];
            ReleaseSRWLockExclusive(exclusive);
        } else {
            EnterCriticalSection(&sections[i]);
            ++counts[i];
            LeaveCriticalSection(&sections[i]);
        }
    }
    return 0;
}

DWORD entry(void) {
    BYTE *page = NULL;
    for (unsigned i = 0; i < 300; ++i) {
        page = VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if (!page)
            return 1;
    }
    sections = (CRITICAL_SECTION *)(page + 16);
    exclusive = (SRWLOCK *)(page + 256);
    InitializeCriticalSection(&sections[0]);
    InitializeCriticalSection(&sections[1]);
    HANDLE waiter = CreateThread(NULL, 0, wait_for_exit, NULL, 0, NULL);
    if (!waiter)
        return 2;
    while (!InterlockedCompareExchange(&ready, 0, 0))
        SwitchToThread();
    HANDLE writers[3];
    for (uintptr_t i = 0; i < 3; ++i)
        writers[i] = CreateThread(NULL, 0, update, (void *)i, 0, NULL);
    if (WaitForMultipleObjects(3, writers, TRUE, 10000) != WAIT_OBJECT_0)
        return 3;
    EnterCriticalSection(sections);
    done = 1;
    WakeConditionVariable(&condition);
    LeaveCriticalSection(sections);
    DWORD code;
    if (WaitForSingleObject(waiter, 1000) != WAIT_OBJECT_0 || !GetExitCodeThread(waiter, &code) || code)
        return 4;
    return counts[0] + counts[1] + counts[2];
}
