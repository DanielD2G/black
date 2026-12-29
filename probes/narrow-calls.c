// The short calls of a 32-bit program, over and over from two threads: every
// way to reach an import, what it takes off the stack, the registers it keeps
// and the state that it must leave alone.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>
#include "checked.h"

#ifndef ROUNDS
#define ROUNDS 30000
#endif

// The linker makes a jump through the import table for these.
#define THUNK(name, bytes, count) \
    __asm__(".globl _thunk_" name "\n_thunk_" name ": jmp *__imp__" name "@" #bytes "\n")
THUNK("EnterCriticalSection", 4, 1);
THUNK("LeaveCriticalSection", 4, 1);
THUNK("TlsGetValue", 4, 1);
THUNK("GetLastError", 0, 0);
void thunk_EnterCriticalSection(void);
void thunk_LeaveCriticalSection(void);
void thunk_TlsGetValue(void);
void thunk_GetLastError(void);

static volatile LONG bad;
static volatile LONG failed;
static CRITICAL_SECTION shared, tried;
static SRWLOCK srw = SRWLOCK_INIT;
static CONDITION_VARIABLE turned = CONDITION_VARIABLE_INIT;
static CRITICAL_SECTION pair;
static int turn;
static volatile int counter, guarded, exclusive;
static DWORD fls, tls;
static HANDLE events[2];

#define CHECK(id, condition) \
    do { if (!(condition)) { InterlockedCompareExchange(&failed, id, 0); return id; } } while (0)

// push dword [esp+4]; mov eax, target; call eax; ret 4
// and, for something without arguments, a call through memory.
typedef struct { uint8_t code[24]; void *target; } Made;

static void *make(Made *m, void *target, int argument) {
    static const uint8_t with[] = {0xff, 0x74, 0x24, 0x04, 0xb8, 0, 0, 0, 0, 0xff, 0xd0, 0xc2, 4, 0};
    static const uint8_t without[] = {0xff, 0x15, 0, 0, 0, 0, 0xc3};
    const uint8_t *from = argument ? with : without;
    for (unsigned i = 0; i < (argument ? sizeof with : sizeof without); ++i) m->code[i] = from[i];
    m->target = target;
    *(void **)(m->code + (argument ? 5 : 2)) = argument ? target : (void *)&m->target;
    return m;
}

static DWORD hammer(int me) {
    static const uint32_t values[] = {0, 1, 0x7fffffff, 0xefffffff, 0xf0000000, 0xf0000010,
                                      0xf0200000, 0xfffe0010, 0xffff0000, 0xffffffff};
    Made *made = VirtualAlloc(0, 65536, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    CHECK(1, made);
    void *enter = make(made, (void *)EnterCriticalSection, 1);
    void *leave = make(made + 1, (void *)LeaveCriticalSection, 1);
    void *error = make(made + 2, (void *)GetLastError, 0);
    void *slot = make(made + 3, (void *)FlsGetValue, 1);
    uint32_t section[] = {(uint32_t)&shared};
    CRITICAL_SECTION own;
    InitializeCriticalSection(&own);
    DWORD id = GetCurrentThreadId();
    LARGE_INTEGER last = {0}, now;
    for (uint32_t i = 0; i < ROUNDS; ++i) {
        uint32_t mark = i * 16 + me;
        SetLastError(mark);
        // Recursion of one to three levels, each entered by another route.
        EnterCriticalSection(&shared);
        int depth = i % 3;
        if (depth > 0) checked(enter, section, 1, &bad);
        if (depth > 1) checked((void *)thunk_EnterCriticalSection, section, 1, &bad);
        int seen = counter;
        counter = seen + 1;
        if (depth > 1) checked(leave, section, 1, &bad);
        CHECK(2, counter == seen + 1);
        if (depth > 0) checked((void *)thunk_LeaveCriticalSection, section, 1, &bad);
        CHECK(3, counter == seen + 1);
        LeaveCriticalSection(&shared);
        CHECK(4, GetLastError() == mark);
        CHECK(5, (uint32_t)checked((void *)thunk_GetLastError, 0, 0, &bad) == mark);
        // Nobody else knows this one.
        EnterCriticalSection(&own);
        EnterCriticalSection(&own);
        CHECK(6, own.DebugInfo && TryEnterCriticalSection(&own));
        for (int k = 0; k < 3; ++k) LeaveCriticalSection(&own);
        if (TryEnterCriticalSection(&tried)) {
            ++guarded;
            uint32_t arguments[] = {(uint32_t)&tried};
            checked((void *)LeaveCriticalSection, arguments, 1, &bad);
        }
        if ((i & 15) == 0) {
            // The section is the program's own memory again after this.
            DeleteCriticalSection(&own);
            for (unsigned k = 0; k < sizeof own; ++k) ((volatile char *)&own)[k] = 0;
            InitializeCriticalSectionAndSpinCount(&own, 100);
        }

        void *value = (void *)values[i % 10];
        FlsSetValue(fls, value);
        TlsSetValue(tls, (void *)(~(uint32_t)value));
        SetLastError(mark);
        CHECK(7, FlsGetValue(fls) == value && GetLastError() == 0);
        uint32_t arguments[] = {tls, fls};
        SetLastError(mark);
        CHECK(8, checked((void *)thunk_TlsGetValue, arguments, 1, &bad) << 32 >> 32 == ~(uint32_t)value);
        CHECK(9, checked(error, 0, 0, &bad) << 32 == 0);
        CHECK(10, (uint32_t)checked(slot, arguments + 1, 1, &bad) == (uint32_t)value);
        CHECK(11, FlsGetValue(5000) == 0 && GetLastError() == ERROR_INVALID_PARAMETER);
        CHECK(12, GetCurrentThreadId() == id);
        CHECK(13, GetCurrentProcess() == (HANDLE)-1 && GetCurrentThread() == (HANDLE)-2);

        CHECK(14, QueryPerformanceCounter(&now) && now.QuadPart >= last.QuadPart);
        last = now;
        if ((i & 7) == 0) SwitchToThread();
        uint32_t *block = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, 40);
        CHECK(15, block && !block[0] && !block[9]);
        block[0] = block[9] = i;
        CHECK(16, HeapFree(GetProcessHeap(), 0, block));
        AcquireSRWLockExclusive(&srw);
        seen = exclusive;
        exclusive = seen + 1;
        CHECK(17, exclusive == seen + 1);
        ReleaseSRWLockExclusive(&srw);
        AcquireSRWLockShared(&srw);
        ReleaseSRWLockShared(&srw);
    }
    // Take turns, which blocks both ways and moves arrays of handles.
    for (int i = 0; i < 300; ++i) {
        EnterCriticalSection(&pair);
        while (turn != me)
            CHECK(18, SleepConditionVariableCS(&turned, &pair, INFINITE));
        turn = !me;
        LeaveCriticalSection(&pair);
        WakeConditionVariable(&turned);
    }
    for (int i = 0; i < 300; ++i) {
        HANDLE wait[] = {GetCurrentProcess(), events[me]};
        if (me) {
            CHECK(19, WaitForMultipleObjects(1, wait + 1, TRUE, INFINITE) == WAIT_OBJECT_0);
            SetEvent(events[0]);
        } else {
            SetEvent(events[1]);
            CHECK(20, WaitForMultipleObjects(1, wait + 1, FALSE, INFINITE) == WAIT_OBJECT_0);
        }
    }
    CHECK(21, WaitForSingleObject(events[me], 0) == WAIT_TIMEOUT);
    DeleteCriticalSection(&own);
    return 0;
}

static DWORD WINAPI other(void *argument) {
    return hammer((int)argument);
}

// A 64-bit number among the parameters, and one behind a pointer.
static int files(void) {
    WCHAR name[MAX_PATH], folder[MAX_PATH];
    if (!GetTempPathW(MAX_PATH, folder) || !GetTempFileNameW(folder, L"ncl", 0, name)) return 40;
    HANDLE f = CreateFileW(name, GENERIC_READ | GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
    if (f == INVALID_HANDLE_VALUE) return 41;
    for (uint32_t i = 0; i < 400; ++i) {
        DWORD done = 0;
        uint32_t back = 0;
        LARGE_INTEGER to = {.QuadPart = 4 * i}, at;
        if (!SetFilePointerEx(f, to, &at, FILE_BEGIN) || at.QuadPart != 4 * i) return 42;
        if (!WriteFile(f, &i, 4, &done, 0) || done != 4) return 43;
        to.QuadPart = -4;
        if (!SetFilePointerEx(f, to, &at, FILE_CURRENT) || at.QuadPart != 4 * i) return 44;
        if (!ReadFile(f, &back, 4, &done, 0) || done != 4 || back != i) return 45;
        if (!GetFileSizeEx(f, &at) || at.QuadPart != 4 * i + 4) return 46;
        uint32_t arguments[] = {(uint32_t)f, 0, 0, (uint32_t)&at, FILE_END};
        if (!(uint32_t)checked((void *)SetFilePointerEx, arguments, 5, &bad)) return 47;
        if (at.QuadPart != 4 * i + 4) return 48;
    }
    CloseHandle(f);
    return DeleteFileW(name) ? 0 : 49;
}

// Much code, so that the link to an import loses its place in the table of
// links, while the import is one that the short way leaves to the dispatcher:
// with one thread there is nobody to switch to.
static int crowd(void) {
    enum { COUNT = 24000 };
    static void *target;
    uint8_t *code = VirtualAlloc(0, COUNT * 16, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    if (!code) return 60;
    target = (void *)SwitchToThread;
    for (int i = 0; i < COUNT; ++i) {
        // inc ecx; dec ecx; call [target]; ret
        uint8_t *p = code + 16 * i;
        p[0] = 0x41;
        p[1] = 0x49;
        p[2] = 0xff;
        p[3] = 0x15;
        *(void **)(p + 4) = &target;
        p[8] = 0xc3;
    }
    uint32_t next = 1;
    for (int i = 0; i < 6 * COUNT; ++i) {
        next = next * 1103515245 + 12345;
        ((int (*)(void))(code + (next >> 12) % COUNT * 16))();
    }
    return VirtualFree(code, 0, MEM_RELEASE) ? 0 : 61;
}

// Takes 16 bytes more off the stack than it was given.
BOOL CALLBACK greedy(INIT_ONCE *once, void *argument, void **context);
__asm__(
    ".globl _greedy@12\n_greedy@12:\n"
    "movl 8(%esp),%eax\n incl (%eax)\n movl $1,%eax\n ret $28\n");

// The frame of a handler, as the compiler of the program would make it.
typedef struct Frame {
    struct Frame *next;
    void *handler;
    void *place[5];
} Frame;

static EXCEPTION_DISPOSITION __cdecl recover(EXCEPTION_RECORD *record, Frame *frame, CONTEXT *context,
                                             void *dispatcher) {
    (void)context;
    (void)dispatcher;
    if (record->ExceptionFlags & 6) return ExceptionContinueSearch;
    RtlUnwind(frame, 0, record, 0);
    __asm__ volatile("movl %0,%%fs:0" ::"r"(frame->next));
    __builtin_longjmp(frame->place, 1);
}

__attribute__((noinline)) static void fail(int fault) {
    if (fault)
        __asm__ volatile("movl $1,16" ::: "memory");
    else
        RaiseException(0xe0001234, 1, 0, 0);
}

// Leaves the place of an exception behind and then only makes short calls.
static BOOL CALLBACK caught(INIT_ONCE *once, void *argument, void **context) {
    (void)once;
    (void)context;
    Frame frame;
    frame.handler = recover;
    __asm__ volatile("movl %%fs:0,%0" : "=r"(frame.next));
    if (!__builtin_setjmp(frame.place)) {
        __asm__ volatile("movl %0,%%fs:0" ::"r"(&frame) : "memory");
        fail(*(volatile int *)argument & 1);
        return FALSE;
    }
    EnterCriticalSection(&shared);
    LeaveCriticalSection(&shared);
    SetLastError(GetLastError() + 1);
    ++*(volatile int *)argument;
    return TRUE;
}

static int callbacks(void) {
    int count = 0;
    for (int i = 0; i < 400; ++i) {
        INIT_ONCE once = INIT_ONCE_STATIC_INIT;
        if (!InitOnceExecuteOnce(&once, i % 3 ? caught : greedy, &count, 0) || count != i + 1) return 62;
        EnterCriticalSection(&shared);
        LeaveCriticalSection(&shared);
        SetLastError(GetLastError());
    }
    return 0;
}

static uint32_t run(void) {
    InitializeCriticalSection(&shared);
    InitializeCriticalSection(&tried);
    InitializeCriticalSection(&pair);
    fls = FlsAlloc(0);
    tls = TlsAlloc();
    events[0] = CreateEventW(0, FALSE, FALSE, 0);
    events[1] = CreateEventW(0, FALSE, FALSE, 0);
    int status = crowd();
    if (!status) status = callbacks();
    if (!status) status = files();
    if (status) return status;
    HANDLE thread = CreateThread(0, 0, other, (void *)1, 0, 0);
    if (!thread) return 50;
    DWORD theirs = 0;
    hammer(0);
    if (failed) return failed;
    if (WaitForSingleObject(thread, INFINITE) || !GetExitCodeThread(thread, &theirs)) return 51;
    if (theirs || failed) return failed;
    if (counter != 2 * ROUNDS || exclusive != 2 * ROUNDS || guarded < ROUNDS) return 52;
    // Each call was checked, and the first ones have run in every tier.
    return bad ? 53 : 0x33320005;
}

uint32_t __stdcall entry(void) { ExitProcess(run()); }
