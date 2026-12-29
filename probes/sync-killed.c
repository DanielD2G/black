#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

static volatile DWORD address, claimed, exited;
static HANDLE ready;
static DWORD slot;

static DWORD WINAPI waiter(void *argument) {
    if (!TlsSetValue(slot, argument) || !SetEvent(ready))
        return 1;
    // Signalling ready does not guarantee that this pthread is parked yet.
    // Remember both releases and recheck the predicate after spurious wakes.
    for (;;) {
        DWORD expected = address;
        if (expected == 2 || (expected == 1 && !InterlockedCompareExchange((volatile LONG *)&claimed, 1, 0)))
            break;
        if (!WaitOnAddress(&address, &expected, sizeof(expected), INFINITE))
            return 1;
    }
    if (TlsGetValue(slot) != argument)
        return 1;
    InterlockedIncrement((volatile LONG *)&exited);
    return 0;
}

static HANDLE start(ULONG_PTR id) {
    HANDLE thread = CreateThread(NULL, 0, waiter, (void *)id, 0, NULL);
    if (!thread || WaitForSingleObject(ready, 2000) != WAIT_OBJECT_0)
        return NULL;
    SwitchToThread();
    return thread;
}

static BOOL finished(HANDLE h, DWORD expected) {
    DWORD result;
    return h && WaitForSingleObject(h, 2000) == WAIT_OBJECT_0 &&
           GetExitCodeThread(h, &result) && result == expected && CloseHandle(h);
}

static void *stack_pointer(HANDLE h) {
    CONTEXT context;
    context.ContextFlags = CONTEXT_CONTROL;
    return GetThreadContext(h, &context) ? (void *)context.Rsp : NULL;
}

static BOOL released(void *p) {
    MEMORY_BASIC_INFORMATION info;
    return VirtualQuery(p, &info, sizeof(info)) == sizeof(info) && info.State == MEM_FREE;
}

uint64_t entry(void) {
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    slot = TlsAlloc();
    if (!ready || slot == TLS_OUT_OF_INDEXES || !TlsSetValue(slot, &slot))
        return 1;
    HANDLE dead = start(7);
    void *old = dead ? stack_pointer(dead) : NULL;
    HANDLE live[3];
    for (unsigned i = 0; i < 3; ++i)
        if (!(live[i] = start(i + 1)))
            return 2;
    if (!old || !TerminateThread(dead, 42) || !finished(dead, 42) || !released(old))
        return 3;
    HANDLE replacement = CreateThread(NULL, 0, waiter, NULL, CREATE_SUSPENDED, NULL);
    void *stack = replacement ? stack_pointer(replacement) : NULL;
    if (!stack || (uintptr_t)old / 65536 != (uintptr_t)stack / 65536)
        return 4;
    volatile uint64_t *guard = (volatile uint64_t *)stack - 8;
    *guard = UINT64_C(0x8877665544332211);
    InterlockedExchange((volatile LONG *)&address, 1);
    WakeByAddressSingle((PVOID)&address);
    if (WaitForMultipleObjects(3, live, FALSE, 2000) >= 3 || exited != 1)
        return 5;
    InterlockedExchange((volatile LONG *)&address, 2);
    WakeByAddressAll((PVOID)&address);
    for (unsigned i = 0; i < 3; ++i)
        if (!finished(live[i], 0))
            return 6;
    if (exited != 3 || *guard != UINT64_C(0x8877665544332211) ||
        TlsGetValue(slot) != &slot || !TlsFree(slot))
        return 7;
    if (!TerminateThread(replacement, 99) || !finished(replacement, 99) ||
        !released(stack) || !CloseHandle(ready))
        return 8;
    return 0x57414b45;
}
