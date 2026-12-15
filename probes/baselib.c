#include <stdbool.h>
#include <stdint.h>
#include <windows.h>

typedef struct { void *handle; } Semaphore;
__declspec(dllimport) int64_t Baselib_Thread_GetCurrentThreadId(void);
__declspec(dllimport) void Baselib_Thread_YieldExecution(void);
__declspec(dllimport) Semaphore Baselib_SystemSemaphore_Create(void);
__declspec(dllimport) Semaphore Baselib_SystemSemaphore_CreateInplace(void *);
__declspec(dllimport) void Baselib_SystemSemaphore_Acquire(Semaphore);
__declspec(dllimport) bool Baselib_SystemSemaphore_TryAcquire(Semaphore);
__declspec(dllimport) bool Baselib_SystemSemaphore_TryTimedAcquire(Semaphore, uint32_t);
__declspec(dllimport) void Baselib_SystemSemaphore_Release(Semaphore, uint32_t);
__declspec(dllimport) void Baselib_SystemSemaphore_Free(Semaphore);
__declspec(dllimport) void Baselib_SystemSemaphore_FreeInplace(Semaphore);

enum { ROUNDS = 512 };
static Semaphore ready, reply;
static volatile unsigned completed;
static DWORD WINAPI worker(void *unused) {
    (void)unused;
    if (Baselib_Thread_GetCurrentThreadId() != GetCurrentThreadId())
        return 1;
    for (unsigned i = 1; i <= ROUNDS; ++i) {
        Baselib_SystemSemaphore_Acquire(ready);
        completed = i;
        Baselib_SystemSemaphore_Release(reply, 1);
    }
    return 0;
}

uint64_t entry(void) {
    uint64_t storage[16] = {0};
    ready = Baselib_SystemSemaphore_CreateInplace(storage);
    reply = Baselib_SystemSemaphore_Create();
    if (!ready.handle || !reply.handle || ready.handle == reply.handle ||
        Baselib_Thread_GetCurrentThreadId() != GetCurrentThreadId())
        return 1;
    if (Baselib_SystemSemaphore_TryAcquire(ready) ||
        Baselib_SystemSemaphore_TryTimedAcquire(reply, 0) ||
        Baselib_SystemSemaphore_TryTimedAcquire(reply, 2))
        return 2;
    Baselib_SystemSemaphore_Release(ready, 2);
    if (!Baselib_SystemSemaphore_TryAcquire(ready) ||
        !Baselib_SystemSemaphore_TryTimedAcquire(ready, 0) ||
        Baselib_SystemSemaphore_TryAcquire(ready))
        return 3;
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    if (!thread)
        return 4;
    Baselib_Thread_YieldExecution();
    for (unsigned i = 1; i <= ROUNDS; ++i) {
        Baselib_SystemSemaphore_Release(ready, 1);
        if (!Baselib_SystemSemaphore_TryTimedAcquire(reply, 2000) || completed != i)
            return 5;
    }
    if (WaitForSingleObject(thread, 2000) != WAIT_OBJECT_0 || !CloseHandle(thread))
        return 6;
    Baselib_SystemSemaphore_Free(reply);
    Baselib_SystemSemaphore_FreeInplace(ready);
    return 0x42410000 | completed;
}
