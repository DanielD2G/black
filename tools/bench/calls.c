// The price of a Windows call in Black while a second guest thread is alive.
// Built twice: the peer either sleeps or keeps using the same functions.
#include <stdint.h>
#include <windows.h>

typedef uint64_t u64;
#define FRAME __attribute__((noinline, noclone))
static DWORD slot;
static CRITICAL_SECTION section;
static HANDLE started, never, file;
static volatile LONG stop;
static volatile u64 sink;

static u64 create(u64 n, BOOL event) {
    u64 bad = 0;
    for (u64 i = 0; i < n; ++i) {
        HANDLE h = event ? CreateEventW(0, 0, 0, 0) : CreateSemaphoreExW(0, 0, 4, 0, 0, 0x1f0003);
        bad += !h || !CloseHandle(h);
    }
    return bad;
}
static u64 semaphores(u64 n) { return create(n, FALSE); }
static u64 events(u64 n) { return create(n, TRUE); }

// What a job system does with one: create, signal, wait, close.
static u64 handoff(u64 n) {
    u64 bad = 0;
    for (u64 i = 0; i < n; ++i) {
        HANDLE h = CreateSemaphoreExW(0, 0, 4, 0, 0, 0x1f0003);
        bad += !ReleaseSemaphore(h, 1, 0) || WaitForSingleObject(h, INFINITE) || !CloseHandle(h);
    }
    return bad;
}

static FRAME u64 deep(unsigned depth, u64 n) {
    volatile u64 pad[6] = {depth};
    if (depth) return deep(depth - 1, n) + pad[1];
    PVOID trace[32];
    u64 bad = 0;
    for (u64 i = 0; i < n; ++i) bad += RtlCaptureStackBackTrace(0, 32, trace, 0) < 16;
    return bad;
}
static u64 stacks(u64 n) { return deep(15, n); }

// One call from each of 4096 places, as in a large program.
#define CALL x += (u64)TlsGetValue(slot);
#define X4(m) m m m m
#define X64(m) X4(X4(X4(m)))
static u64 sites(u64 n) {
    u64 x = 0;
    for (u64 i = 0; i < n; i += 4096) { X64(X64(CALL)) }
    return x != (n + 4095) / 4096 * 4096;
}

static u64 locks(u64 n) {
    for (u64 i = 0; i < n; ++i) {
        EnterCriticalSection(&section);
        ++sink;
        LeaveCriticalSection(&section);
    }
    return 0;
}

static u64 writes(u64 n) {
    char data[64] = "a line of a game's log";
    u64 bad = SetFilePointer(file, 0, 0, FILE_BEGIN) != 0;
    for (u64 i = 0; i < n; ++i) {
        DWORD done;
        if (!(i & 4095)) SetFilePointer(file, 0, 0, FILE_BEGIN);
        bad += !WriteFile(file, data, sizeof(data), &done, 0) || done != sizeof(data);
    }
    return bad;
}

// No native version: the plain round trip through the dispatcher.
static u64 dispatcher(u64 n) {
    u64 bad = 0;
    for (u64 i = 0; i < n; ++i) bad += !IsValidCodePage(1252);
    return bad;
}

// A round trip between two threads that sleep on one value.
static volatile LONG turn;
static void pass(LONG from) {
    LONG value;
    while ((value = turn) != from) WaitOnAddress(&turn, &value, sizeof(value), INFINITE);
    InterlockedExchange(&turn, !from);
    WakeByAddressSingle((void *)&turn);
}
static DWORD WINAPI echo(void *unused) {
    (void)unused;
    while (!stop) pass(1);
    return 0;
}
static u64 address(u64 n) {
    static HANDLE thread;
    if (!thread) thread = CreateThread(0, 0, echo, 0, 0, 0);
    for (u64 i = 0; i < n; ++i) pass(0);
    return !thread;
}

typedef u64 (*Kernel)(u64);
static const struct { const char *name; Kernel run; } kernels[] = {
    {"semaphores", semaphores}, {"events", events}, {"handoff", handoff}, {"stacks", stacks},
    {"sites", sites}, {"locks", locks}, {"writes", writes}, {"dispatcher", dispatcher},
    {"address", address}};
enum { KERNELS = sizeof(kernels) / sizeof(*kernels), REPEATS = 7 };

static u64 now(void) {
    LARGE_INTEGER v;
    QueryPerformanceCounter(&v);
    return v.QuadPart;
}

static void report(const char *name, u64 ns, u64 count, u64 bad) {
    char line[128], *p = line;
    for (const char *s = "case "; *s; ++s) *p++ = *s;
    while (*name) *p++ = *name++;
    const u64 values[] = {ns, count, bad};
    for (unsigned i = 0; i < 3; ++i) {
        *p++ = ' ';
        for (int shift = 60; shift >= 0; shift -= 4) *p++ = "0123456789abcdef"[values[i] >> shift & 15];
    }
    *p = 0;
    OutputDebugStringA(line);
}

static DWORD WINAPI peer(void *unused) {
    (void)unused;
    SetEvent(started);
#ifdef BUSY
    PVOID trace[8];
    volatile u64 own = 0; // sharing a line with the timed thread would skew it
    while (!stop) {
        for (int i = 0; i < 2000; ++i) own = own + i;
        handoff(1);
        RtlCaptureStackBackTrace(0, 8, trace, 0);
        IsValidCodePage(1252);
    }
    return 0;
#else
    return WaitForSingleObject(never, INFINITE);
#endif
}

void entry(void) {
    InitializeCriticalSection(&section);
    slot = TlsAlloc();
    TlsSetValue(slot, (void *)1);
    file = CreateFileW(L"bench-calls.tmp", GENERIC_READ | GENERIC_WRITE, 0, 0, CREATE_ALWAYS,
                       FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_DELETE_ON_CLOSE, 0);
    started = CreateEventW(0, 1, 0, 0);
    never = CreateEventW(0, 1, 0, 0);
    CreateThread(0, 0, peer, 0, 0, 0);
    WaitForSingleObject(started, INFINITE);
    for (unsigned i = 0; i < KERNELS; ++i) {
        u64 count = 4096, best, bad = 0;
        for (;; count *= 2) {
            u64 start = now();
            bad |= kernels[i].run(count);
            best = now() - start;
            if (best >= 15000000 || count > 1u << 28) break;
        }
        for (int n = 0; n < REPEATS; ++n) {
            u64 start = now();
            bad |= kernels[i].run(count);
            u64 elapsed = now() - start;
            if (elapsed < best) best = elapsed;
        }
        report(kernels[i].name, best, count, bad);
    }
    stop = 1;
    CloseHandle(file);
    ExitProcess(0);
}
