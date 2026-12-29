// Calls, callbacks, threads and exceptions of a 32-bit program.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>

// The directory a compiler would emit for one thread-local variable.
static int template[2] = {5, 6};
static DWORD slot = 1234;
static void NTAPI attach(void *module, DWORD reason, void *reserved);
static PIMAGE_TLS_CALLBACK callbacks[] = {attach, 0};
const IMAGE_TLS_DIRECTORY32 _tls_used = {
    (DWORD)template, (DWORD)(template + 2), (DWORD)&slot, (DWORD)callbacks, 8, 0};
static int *locals(void) {
    int **slots;
    __asm__("movl %%fs:0x2c, %0" : "=r"(slots));
    return slots[slot];
}
#define local (*locals())
static volatile LONG attached;
static void NTAPI attach(void *module, DWORD reason, void *reserved) {
    (void)module; (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) InterlockedAdd(&attached, 100);
    if (reason == DLL_THREAD_ATTACH) InterlockedAdd(&attached, 1);
}

static CRITICAL_SECTION section;
static CONDITION_VARIABLE ready;
static SRWLOCK srw = SRWLOCK_INIT;
static INIT_ONCE once = INIT_ONCE_STATIC_INIT;
static volatile LONG total;
static int turn;

static DWORD WINAPI worker(void *arg) {
    if (local != 5 || locals()[1] != 6 || locals()[2] || locals()[3]) return 1;
    local += (int)(INT_PTR)arg;
    for (int i = 0; i < 1000; ++i) {
        EnterCriticalSection(&section);
        ++total;
        LeaveCriticalSection(&section);
    }
    EnterCriticalSection(&section);
    ++turn;
    WakeAllConditionVariable(&ready);
    LeaveCriticalSection(&section);
    return 100 + local;
}

static BOOL CALLBACK first(INIT_ONCE *o, void *arg, void **context) {
    (void)o;
    *(int *)arg += 1;
    *context = (void *)0x1230;
    return TRUE;
}

static LONG WINAPI vectored(EXCEPTION_POINTERS *p) {
    if (p->ExceptionRecord->ExceptionCode != 0xe0001234) return EXCEPTION_CONTINUE_SEARCH;
    if (p->ExceptionRecord->NumberParameters != 2 ||
        p->ExceptionRecord->ExceptionInformation[1] != 77) return EXCEPTION_CONTINUE_SEARCH;
    ++turn;
    return EXCEPTION_CONTINUE_EXECUTION;
}

// A frame handler as the compilers of the time made them: a chain in fs:0.
struct frame { struct frame *next; void *handler; };
static uint32_t caught;
static EXCEPTION_DISPOSITION __cdecl handler(EXCEPTION_RECORD *r, void *f, CONTEXT *c, void *d) {
    (void)f; (void)d;
    if (r->ExceptionFlags & 6) return ExceptionContinueSearch;
    if (r->ExceptionCode != EXCEPTION_ACCESS_VIOLATION || r->ExceptionInformation[1] != 0x10)
        return ExceptionContinueSearch;
    caught = c->Eip;
    c->Eip += 2;
    c->Eax = 0x99;
    return ExceptionContinueExecution;
}

static uint32_t fault(void) {
    struct frame f;
    uint32_t value;
    f.handler = handler;
    __asm__ volatile("movl %%fs:0, %0" : "=r"(f.next));
    __asm__ volatile("movl %0, %%fs:0" : : "r"(&f) : "memory");
    __asm__ volatile("movl $0x10, %%ecx\n\tmovl (%%ecx), %%eax\n\tmovl %%eax, %0"
                     : "=r"(value) : : "eax", "ecx", "memory");
    __asm__ volatile("movl %0, %%fs:0" : : "r"(f.next) : "memory");
    return value;
}

// The compiler asks for it, and there is no runtime.
void *memset(void *to, int value, size_t size) {
    void *at = to;
    __asm__ volatile("rep stosb" : "+D"(at), "+c"(size) : "a"(value) : "memory");
    return to;
}

extern const char __ImageBase;
static volatile LONG spinning;
static HANDLE asleep;

// Spins with known registers until the context that it gets says otherwise.
static DWORD WINAPI spinner(void *arg) {
    uint32_t b = 0x1111, s = 0x2222, d = 0x3333;
    double real = 0;
    (void)arg;
    __asm__ volatile("push %%ebp\n\tfldpi\n\tfld1\n\tmov $0x4444, %%ebp\n\t"
                     "movl $1, %4\n"
                     "1: cmp $0x7777, %%ebx\n\tjne 1b\n\t"
                     "pop %%ebp\n\tfstp %%st(0)\n\tfstpl %3"
                     : "+b"(b), "+S"(s), "+D"(d), "=m"(real), "=m"(spinning)
                     :
                     : "cc", "memory");
    if (real < 3.14 || real > 3.15 || s != 0x2222 || d != 0x8888) return 1;
    return 0x55;
}

static DWORD WINAPI sleeper(void *arg) {
    InterlockedIncrement(&spinning);
    return WaitForSingleObject(asleep, INFINITE) == WAIT_OBJECT_0 ? (DWORD)(INT_PTR)arg : 1;
}

static struct { CONTEXT c; uint32_t guard[200]; } state;
static int guarded(void) {
    for (int i = 0; i < 200; ++i)
        if (state.guard[i] != 0xa5a5a5a5) return 0;
    return 1;
}
static int context(DWORD flags, HANDLE thread) {
    for (int i = 0; i < 200; ++i) state.guard[i] = 0xa5a5a5a5;
    memset(&state.c, 0x5a, sizeof state.c);
    state.c.ContextFlags = flags;
    return GetThreadContext(thread, &state.c) && guarded();
}

// Threads of a 32-bit program have the small context.
static uint32_t contexts(void) {
    DWORD code = 0;
    HANDLE t = CreateThread(0, 0, spinner, 0, 0, 0);
    if (!t) return 40;
    while (!spinning) SwitchToThread();
    if (SuspendThread(t) != 0) return 41;
    if (!context(CONTEXT_CONTROL, t)) return 42;
    if (state.c.Ebp != 0x4444 || state.c.Ebx != 0x5a5a5a5a || state.c.FloatSave.ControlWord != 0x5a5a5a5a)
        return 43;
    uint32_t at = state.c.Eip - (uint32_t)spinner;
    if (at > 200 || state.c.SegCs != 0x23) return 44;
    if (!context(CONTEXT_ALL, t)) return 45;
    if (state.c.Ebx != 0x1111 || state.c.Esi != 0x2222 || state.c.Edi != 0x3333) return 46;
    // Two registers are in use: 1 on top of pi.
    if ((state.c.FloatSave.StatusWord >> 11 & 7) != 6 ||
        (state.c.FloatSave.TagWord & 0xffff) != 0x0fff ||
        state.c.FloatSave.RegisterArea[7] != 0x80 || state.c.FloatSave.RegisterArea[9] != 0x3f ||
        state.c.FloatSave.RegisterArea[18] != 0x00 || state.c.FloatSave.RegisterArea[19] != 0x40)
        return 47;
    if (state.c.ExtendedRegisters[4] != 0xc0 || state.c.ExtendedRegisters[32 + 7] != 0x80) return 48;
    state.c.Ebx = 0x7777;
    state.c.Edi = 0x8888;
    if (!SetThreadContext(t, &state.c) || ResumeThread(t) != 1) return 49;
    if (WaitForSingleObject(t, INFINITE) || !GetExitCodeThread(t, &code) || code != 0x55) return 50;
    CloseHandle(t);

    spinning = 0;
    asleep = CreateEventW(0, TRUE, FALSE, 0);
    t = CreateThread(0, 0, sleeper, (void *)0x66, 0, 0);
    while (!spinning) SwitchToThread();
    Sleep(20);
    if (SuspendThread(t) != 0 || !context(CONTEXT_FULL, t)) return 51;
    MEMORY_BASIC_INFORMATION code_at, stack_at;
    if (!VirtualQuery((void *)state.c.Eip, &code_at, sizeof code_at) || !(code_at.Type & MEM_IMAGE) ||
        !VirtualQuery((void *)state.c.Esp, &stack_at, sizeof stack_at) || stack_at.State != MEM_COMMIT)
        return 52;
    // Nothing changes when it takes back what it had.
    if (!SetThreadContext(t, &state.c) || ResumeThread(t) != 1 || !SetEvent(asleep)) return 53;
    if (WaitForSingleObject(t, INFINITE) || !GetExitCodeThread(t, &code) || code != 0x66) return 54;
    CloseHandle(t);
    CloseHandle(asleep);

    for (int i = 0; i < 200; ++i) state.guard[i] = 0xa5a5a5a5;
    RtlCaptureContext(&state.c);
    if (!guarded() || state.c.SegCs != 0x23 || state.c.Eip - (uint32_t)&__ImageBase > 0x100000) return 55;
    return 0;
}

static uint32_t run(void) {
    if (sizeof(void *) != 4) return 1;
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    if (info.dwPageSize != 4096 || (uintptr_t)info.lpMaximumApplicationAddress < 0x10000) return 2;
    char *p = VirtualAlloc(0, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (!p) return 3;
    MEMORY_BASIC_INFORMATION m;
    if (VirtualQuery(p + 5000, &m, sizeof m) != sizeof m || m.AllocationBase != p ||
        m.BaseAddress != p + 4096 || m.RegionSize != (1 << 20) - 4096 || m.Protect != PAGE_READWRITE)
        return 4;
    if (!VirtualFree(p, 0, MEM_RELEASE)) return 5;
    HANDLE heap = GetProcessHeap();
    char *h = HeapAlloc(heap, HEAP_ZERO_MEMORY, 100000);
    if (!h || h[99999] || HeapSize(heap, 0, h) != 100000) return 6;
    HeapFree(heap, 0, h);

    LARGE_INTEGER a, b;
    if (!QueryPerformanceFrequency(&a) || a.QuadPart < 1000 || !QueryPerformanceCounter(&b)) return 7;

    InitializeCriticalSection(&section);
    InitializeConditionVariable(&ready);
    HANDLE threads[3];
    for (int i = 0; i < 3; ++i)
        if (!(threads[i] = CreateThread(0, 0, worker, (void *)(INT_PTR)(i + 1), 0, 0))) return 8;
    EnterCriticalSection(&section);
    while (turn < 3)
        if (!SleepConditionVariableCS(&ready, &section, INFINITE)) return 9;
    LeaveCriticalSection(&section);
    if (WaitForMultipleObjects(3, threads, TRUE, INFINITE) != WAIT_OBJECT_0) return 10;
    for (int i = 0; i < 3; ++i) {
        DWORD code;
        if (!GetExitCodeThread(threads[i], &code) || code != (DWORD)(106 + i)) return 11;
        CloseHandle(threads[i]);
    }
    if (total != 3000 || local != 5 || attached != 103) return 12;
    AcquireSRWLockExclusive(&srw);
    if (TryAcquireSRWLockShared(&srw)) return 13;
    ReleaseSRWLockExclusive(&srw);
    int runs = 0;
    void *context;
    for (int i = 0; i < 2; ++i)
        if (!InitOnceExecuteOnce(&once, first, &runs, &context) || context != (void *)0x1230) return 14;
    if (runs != 1) return 15;

    void *(WINAPI *get)(HMODULE, const char *) = (void *)GetProcAddress;
    HMODULE k = GetModuleHandleW(L"kernel32.dll");
    DWORD(WINAPI *id)(void) = get(k, "GetCurrentThreadId");
    if (!id || id() != GetCurrentThreadId() || get(k, "NoSuchFunction")) return 16;

    // Nobody has to say how large it is before it is written.
    STARTUPINFOW start;
    memset(&start, 0x11, sizeof start);
    start.cb = 20;
    GetStartupInfoW(&start);
    if (start.cb != sizeof start || start.dwFlags & 0x11000000 ||
        start.hStdError == (HANDLE)0x11111111) return 33;
    // Windows does not look at this size, and programs give the one of the pointer.
    SECURITY_ATTRIBUTES inherited = {sizeof(LPSECURITY_ATTRIBUTES), 0, TRUE};
    HANDLE event = CreateEventW(&inherited, TRUE, FALSE, 0);
    DWORD flags = 0;
    if (!GetHandleInformation(event, &flags) || flags != HANDLE_FLAG_INHERIT ||
        inherited.nLength != 4) return 34;
    CloseHandle(event);
    // Nothing comes behind the size that a program names, right or wrong.
    CURSORINFO cursor = {.cbSize = 16, .ptScreenPos = {-7, -7}};
    GetCursorInfo(&cursor);
    if (cursor.cbSize != 16 || cursor.ptScreenPos.y != -7) return 35;

    char text[64];
    if (wsprintfA(text, "%s %d %I64x", "ab", -7, 0x123456789aLL) != 16 ||
        lstrcmpA(text, "ab -7 123456789a")) return 17;

    WCHAR name[MAX_PATH], folder[MAX_PATH];
    if (!GetTempPathW(MAX_PATH, folder) || !GetTempFileNameW(folder, L"nrw", 0, name)) return 18;
    HANDLE f = CreateFileW(name, GENERIC_READ | GENERIC_WRITE, 0, 0, CREATE_ALWAYS,
                           FILE_FLAG_OVERLAPPED, 0);
    if (f == INVALID_HANDLE_VALUE) return 19;
    OVERLAPPED o = {0};
    o.hEvent = CreateEventW(0, TRUE, FALSE, 0);
    o.Offset = 10;
    DWORD done = 0;
    if (!WriteFile(f, "hello", 5, 0, &o) && GetLastError() != ERROR_IO_PENDING) return 20;
    if (!GetOverlappedResult(f, &o, &done, TRUE) || done != 5) return 21;
    LARGE_INTEGER size;
    if (!GetFileSizeEx(f, &size) || size.QuadPart != 15) return 22;
    ResetEvent(o.hEvent);
    o.Offset = 12;
    if (!ReadFile(f, text, 3, 0, &o) && GetLastError() != ERROR_IO_PENDING) return 23;
    if (!GetOverlappedResult(f, &o, &done, TRUE) || done != 3 || text[0] != 'l' || text[2] != 'o')
        return 24;
    CloseHandle(o.hEvent);
    HANDLE port = CreateIoCompletionPort(f, 0, 0x55, 1);
    if (!port) return 29;
    OVERLAPPED io = {0}, *ended = 0;
    io.Offset = 10;
    ULONG_PTR key = 0;
    if (!ReadFile(f, text, 4, 0, &io) && GetLastError() != ERROR_IO_PENDING) return 30;
    if (!GetQueuedCompletionStatus(port, &done, &key, &ended, INFINITE) || ended != &io ||
        done != 4 || key != 0x55 || io.InternalHigh != 4 || text[0] != 'h') return 31;
    OVERLAPPED_ENTRY entries[4];
    ULONG count = 0;
    if (!PostQueuedCompletionStatus(port, 7, 8, &io) ||
        !PostQueuedCompletionStatus(port, 9, 10, (OVERLAPPED *)0x1234) ||
        !GetQueuedCompletionStatusEx(port, entries, 4, &count, INFINITE, FALSE) || count != 2 ||
        entries[0].lpOverlapped != &io || entries[0].dwNumberOfBytesTransferred != 7 ||
        entries[0].lpCompletionKey != 8 || entries[1].lpOverlapped != (OVERLAPPED *)0x1234 ||
        entries[1].lpCompletionKey != 10) return 32;
    CloseHandle(port);
    CloseHandle(f);
    WIN32_FIND_DATAW found;
    HANDLE search = FindFirstFileW(name, &found);
    if (search == INVALID_HANDLE_VALUE || found.nFileSizeLow != 15) return 25;
    FindClose(search);
    if (!DeleteFileW(name)) return 26;

    turn = 0;
    void *v = AddVectoredExceptionHandler(1, vectored);
    ULONG_PTR values[2] = {1, 77};
    RaiseException(0xe0001234, 0, 2, values);
    if (turn != 1 || !RemoveVectoredExceptionHandler(v)) return 27;
    if (fault() != 0x99 || !caught) return 28;
    uint32_t status = contexts();
    return status ? status : 0x33320002;
}

uint32_t __stdcall entry(void) { ExitProcess(run()); }
