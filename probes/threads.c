#include <stdint.h>
#include <windows.h>

enum { SLOT_LIMIT = TLS_MINIMUM_AVAILABLE + 1024 };
static DWORD held[SLOT_LIMIT], count, slot, expanded;
static HANDLE gate, ready;
static volatile DWORD value, entered;

static int hold(DWORD id) {
    if (id == TLS_OUT_OF_INDEXES || count == SLOT_LIMIT) return 0;
    held[count++] = id;
    return 1;
}

static int reserve_slots(void) {
    slot = expanded = TLS_OUT_OF_INDEXES;
    while (slot == TLS_OUT_OF_INDEXES || expanded == TLS_OUT_OF_INDEXES) {
        DWORD id = TlsAlloc();
        if (!hold(id)) return 0;
        if (id < TLS_MINIMUM_AVAILABLE) slot = id;
        // A nonzero expansion offset also checks the x64 slot stride.
        if (id > TLS_MINIMUM_AVAILABLE) expanded = id;
    }
    return 1;
}

static int recycle(DWORD id) {
    if (!TlsFree(id)) return 0;
    DWORD next;
    while ((next = TlsAlloc()) != id)
        if (!hold(next)) return 0;
    return 1;
}

static void *volatile *direct(DWORD id) {
    if (id < TLS_MINIMUM_AVAILABLE) {
        BYTE *teb;
        __asm__ volatile("movq %%gs:0x30, %0" : "=r"(teb) : : "memory");
        return (void *volatile *)(teb + 0x1480) + id;
    }
    void *volatile *extra;
    __asm__ volatile("movq %%gs:0x1780, %0" : "=r"(extra) : : "memory");
    return extra ? extra + (id - TLS_MINIMUM_AVAILABLE) : NULL;
}

static int roundtrip(DWORD id, void *initial, void *final) {
    void *volatile *cell = direct(id);
    SetLastError(71);
    if ((cell && *cell) || TlsGetValue(id) || GetLastError() != ERROR_SUCCESS) return 0;
    if (!TlsSetValue(id, initial)) return 0;
    cell = direct(id);
    if (!cell || *cell != initial) return 0;
    *cell = final;
    SetLastError(72);
    return TlsGetValue(id) == final && GetLastError() == ERROR_SUCCESS;
}

static DWORD WINAPI worker(void *arg) {
    entered = 1;
    DWORD old = ~0u;
    if (!SetThreadErrorMode(SEM_NOGPFAULTERRORBOX, &old) || old || GetThreadErrorMode() != SEM_NOGPFAULTERRORBOX)
        return 20;
    if (GetCurrentThreadId() == 1 || TlsGetValue(slot) != NULL) return 1;
    if (!roundtrip(slot, &slot, arg) || !roundtrip(expanded, &expanded, &ready)) return 2;
    SetLastError(89);
    if (WaitForSingleObject(gate, INFINITE) != WAIT_OBJECT_0) return 3;
    if (GetThreadErrorMode() != SEM_NOGPFAULTERRORBOX) return 21;
    if (GetLastError() != 89 || TlsGetValue(slot) != arg || TlsGetValue(expanded) != &ready) return 4;
    if (!SetEvent(ready) || WaitForSingleObject(gate, INFINITE) != WAIT_OBJECT_0) return 5;
    if (!roundtrip(slot, arg, &slot) || !roundtrip(expanded, &ready, &expanded)) return 6;
    value = (DWORD)(uintptr_t)arg;
    return 0;
}

uint64_t entry(void) {
    DWORD id;
    DWORD old = ~0u;
    if (!SetThreadErrorMode(SEM_FAILCRITICALERRORS, &old) || old || GetErrorMode() != 0) return 20;
    if (SetThreadErrorMode(8, &old) || GetLastError() != ERROR_INVALID_PARAMETER || old) return 21;
    gate = CreateEventW(NULL, FALSE, FALSE, NULL);
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!gate || !ready || !reserve_slots()) return 1;
    if (!roundtrip(slot, &slot, (void *)41) || !roundtrip(expanded, &expanded, &gate)) return 13;
    SetLastError(11);
    HANDLE thread = CreateThread(NULL, 0, worker, (void *)42, CREATE_SUSPENDED, &id);
    if (!thread || !id || id == GetCurrentThreadId() || GetLastError() != 11) return 2;
    HANDLE process = GetCurrentProcess(), copy, self;
    if (!DuplicateHandle(process,GetCurrentThread(),process,&self,0,FALSE,DUPLICATE_SAME_ACCESS)
        || GetThreadId(self)!=GetCurrentThreadId() || !CloseHandle(self)) return 11;
    if (!DuplicateHandle(process,thread,process,&copy,0,FALSE,DUPLICATE_SAME_ACCESS)
        || GetThreadId(copy)!=id || !CloseHandle(thread)) return 12;
    if (ResumeThread(thread) != (DWORD)-1 || GetLastError()!=ERROR_INVALID_HANDLE || !CloseHandle(copy)) return 24;
    HANDLE query = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, TRUE, id);
    DWORD flags, code;
    if (!query || GetThreadId(query)!=id || !GetHandleInformation(query, &flags) || flags!=HANDLE_FLAG_INHERIT
        || !GetExitCodeThread(query, &code) || code!=STILL_ACTIVE) return 25;
    if (ResumeThread(query)!=(DWORD)-1 || GetLastError()!=ERROR_ACCESS_DENIED
        || SetThreadPriority(query, THREAD_PRIORITY_NORMAL) || GetLastError()!=ERROR_ACCESS_DENIED
        || WaitForSingleObject(query, 0)!=WAIT_FAILED || GetLastError()!=ERROR_ACCESS_DENIED) return 26;
    thread = OpenThread(THREAD_ALL_ACCESS, FALSE, id);
    if (!thread || thread==query || GetThreadId(thread)!=id) return 27;
    CONTEXT context;
    context.ContextFlags = CONTEXT_CONTROL | CONTEXT_INTEGER;
    if (GetThreadContext(query, &context) || GetLastError()!=ERROR_ACCESS_DENIED) return 28;
    if (!GetThreadContext(thread, &context) || !context.Rsp || !context.Rip) return 9;
    if (!SetThreadContext(thread, &context)) return 10;
    SwitchToThread();
    if (entered || SuspendThread(thread) != 1 || ResumeThread(thread) != 2) return 7;
    SwitchToThread();
    if (entered || ResumeThread(thread) != 1) return 8;
    if (WaitForSingleObject(thread, 0) != WAIT_TIMEOUT || value != 0) return 3;
    context.Rsp = context.Rip = 0;
    if (!GetThreadContext(thread, &context) || !context.Rsp || !context.Rip) return 23;
    HANDLE signals[] = {ready, thread};
    if (!SetEvent(gate) || WaitForMultipleObjects(2, signals, FALSE, INFINITE) != WAIT_OBJECT_0) return 14;
    if (TlsGetValue(slot) != (void *)41 || TlsGetValue(expanded) != &gate) return 15;
    if (!recycle(slot) || !recycle(expanded)) return 16;
    if (!roundtrip(slot, &ready, (void *)41) || !roundtrip(expanded, &slot, &gate)) return 17;
    if (!SetEvent(gate) || WaitForSingleObject(thread, INFINITE) != WAIT_OBJECT_0) return 4;
    if (!GetExitCodeThread(query, &code) || code || !CloseHandle(query)) return 29;
    if (WaitForSingleObject(gate, 0) != WAIT_TIMEOUT || TlsGetValue(slot) != (void *)41 ||
        TlsGetValue(expanded) != &gate) return 5;
    for (DWORD i = 0; i < count; ++i)
        if (!TlsFree(held[i])) return 18;
    if (!CloseHandle(thread) || !CloseHandle(gate) || !CloseHandle(ready)) return 6;
    if (GetThreadErrorMode() != SEM_FAILCRITICALERRORS || !SetThreadErrorMode(0, NULL) || GetThreadErrorMode())
        return 22;
    return value;
}
