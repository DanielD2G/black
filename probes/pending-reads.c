// Overlapped reads of a file on disk that are still under way when the program
// waits for them, cancels them, closes the file, or ends. tools/check-reads makes
// the file, whose 32-bit words hold their own index times 0x9e3779b1.
#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>
#include <x86intrin.h>

#define LONGS 262144u
#define SIZE (LONGS * 4)
#define DEPTH 8
#define CANCELLED 0xc0000120

typedef struct {
    OVERLAPPED ov;
    uint32_t first;
    uint32_t count;
    uint32_t *data;
} Read;

static HANDLE file, port, ready, never;
static uint32_t *memory;
static Read reads[DEPTH];
static const WCHAR *const path = L"reads.bin";
static const ULONG_PTR key = (ULONG_PTR)0x123456789abcdef0ULL;

static HANDLE open(void) {
    HANDLE h = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    return h != INVALID_HANDLE_VALUE && CreateIoCompletionPort(h, port, key, 0) == port ? h : NULL;
}

// Every read has its own part of the file and of memory, which it finds empty.
static BOOL submit(unsigned i, uint32_t first, uint32_t count, HANDLE event) {
    Read *r = &reads[i];
    r->first = first;
    r->count = count;
    r->data = memory + i * LONGS;
    r->data[0] = r->data[count - 1] = ~(first * 0x9e3779b1u);
    r->ov = (OVERLAPPED){.Offset = first * 4, .hEvent = event};
    SetLastError(0);
    return ReadFile(file, r->data, count * 4, NULL, &r->ov) || GetLastError() == ERROR_IO_PENDING;
}

static BOOL arrived(const Read *r) {
    for (uint32_t i = 0; i < r->count; i += i + 257 < r->count ? 257 : 1)
        if (r->data[i] != (r->first + i) * 0x9e3779b1u)
            return FALSE;
    return !r->ov.Internal && r->ov.InternalHigh == r->count * 4;
}

static Read *receive(DWORD ms) {
    DWORD bytes = 0;
    ULONG_PTR tag = 0;
    OVERLAPPED *ov = NULL;
    if (!GetQueuedCompletionStatus(port, &bytes, &tag, &ov, ms))
        return NULL;
    Read *r = (Read *)ov;
    return tag == key && bytes == r->count * 4 && arrived(r) ? r : NULL;
}

static BOOL empty(void) {
    DWORD bytes;
    ULONG_PTR tag;
    OVERLAPPED *ov = &reads[0].ov;
    return !GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 0) && !ov && GetLastError() == WAIT_TIMEOUT;
}

static HANDLE run(LPTHREAD_START_ROUTINE proc, void *arg) {
    return CreateThread(NULL, 0, proc, arg, 0, NULL);
}

static BOOL joined(HANDLE thread, DWORD expected) {
    DWORD code;
    return thread && WaitForSingleObject(thread, 5000) == WAIT_OBJECT_0 && GetExitCodeThread(thread, &code) &&
           code == expected && CloseHandle(thread);
}

static DWORD WINAPI idle(void *unused) {
    (void)unused;
    return WaitForSingleObject(never, INFINITE);
}

static VOID CALLBACK called(void *arg, BOOLEAN expired) {
    if (!expired)
        SetEvent(arg);
}

static VOID CALLBACK counted(void *arg, BOOLEAN expired) {
    if (!expired)
        InterlockedIncrement(arg);
}

static VOID CALLBACK extended(DWORD error, DWORD bytes, OVERLAPPED *ov) {
    ((Read *)ov)->count = error ? 0 : bytes;
}

static VOID CALLBACK apc(ULONG_PTR arg) {
    InterlockedIncrement((LONG *)arg);
}

static unsigned waits(void) {
    // Long and short ones, one at a time.
    for (unsigned i = 0; i < 200; ++i)
        if (!submit(0, i * 7, i % 3 ? 16 : LONGS / 2, NULL) || receive(i & 1 ? INFINITE : 5000) != &reads[0])
            return 1;

    // All at once, in whatever order they end.
    unsigned seen = 0;
    for (unsigned i = 0; i < DEPTH; ++i)
        if (!submit(i, i * 1000, 200000 - i * 20000, NULL))
            return 2;
    for (unsigned i = 0; i < DEPTH; ++i) {
        Read *r = receive(5000);
        if (!r)
            return 3;
        seen |= 1u << (r - reads);
    }
    if (seen != (1u << DEPTH) - 1 || !empty())
        return 4;

    // Several packets per call.
    for (unsigned i = 0; i < DEPTH; ++i)
        if (!submit(i, i * 31, i & 1 ? 100000 : 64, NULL))
            return 5;
    for (unsigned got = 0; got < DEPTH;) {
        OVERLAPPED_ENTRY list[DEPTH];
        ULONG n = 0;
        if (!GetQueuedCompletionStatusEx(port, list, DEPTH, &n, 5000, FALSE) || !n)
            return 6;
        for (ULONG i = 0; i < n; ++i) {
            Read *r = (Read *)list[i].lpOverlapped;
            if (list[i].lpCompletionKey != key || list[i].Internal || !arrived(r) ||
                list[i].dwNumberOfBytesTransferred != r->count * 4)
                return 7;
            seen ^= 1u << (r - reads);
        }
        got += n;
    }
    if (seen || !empty())
        return 8;

    // A limit too short for the read does not lose its packet.
    for (unsigned i = 0; i < 20; ++i) {
        Read *r = NULL;
        if (!submit(1, i, LONGS - i, NULL))
            return 9;
        for (unsigned turn = 0; !r && turn < 5000; ++turn) {
            r = receive(turn & 1);
            if (!r && GetLastError() != WAIT_TIMEOUT)
                return 10;
        }
        if (r != &reads[1] || !empty())
            return 11;
    }
    return 0;
}

// With one thread at a time a read has already ended when the call returns, and
// only its packet shows that. So the serial mode skips this and the parts that need
// two threads at once.
static unsigned results(void) {
    DWORD bytes;
    for (unsigned i = 0; i < 20; ++i) {
        // Asking until it is there.
        if (!submit(2, i, LONGS - 2 * i, NULL))
            return 1;
        while (!GetOverlappedResult(file, &reads[2].ov, &bytes, FALSE))
            if (GetLastError() != ERROR_IO_INCOMPLETE)
                return 2;
        if (bytes != reads[2].count * 4 || !arrived(&reads[2]) || receive(0) != &reads[2])
            return 3;
        // Sleeping until it is there.
        if (!submit(3, i, LONGS - 3 * i, NULL) || !GetOverlappedResult(file, &reads[3].ov, &bytes, TRUE) ||
            bytes != reads[3].count * 4 || !arrived(&reads[3]) || receive(0) != &reads[3])
            return 4;
        // Looking at memory only, without a single call.
        if (!submit(4, i, LONGS - 4 * i, NULL))
            return 5;
        while (*(volatile ULONG_PTR *)&reads[4].ov.Internal == STATUS_PENDING)
            ;
        MemoryBarrier();
        if (!arrived(&reads[4]) || receive(5000) != &reads[4])
            return 6;
    }
    // An event ends the wait, with and without a packet.
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!event || !submit(5, 9, 5000, event) || WaitForSingleObject(event, 5000) || !arrived(&reads[5]) ||
        receive(5000) != &reads[5])
        return 7;
    if (!submit(5, 11, 6000, (HANDLE)((ULONG_PTR)event | 1)) || WaitForSingleObject(event, 5000) ||
        !arrived(&reads[5]) || !empty() || !CloseHandle(event))
        return 8;
    // The memory may be gone when the read ends, but its packet still comes.
    for (unsigned i = 0; i < 20; ++i) {
        DWORD bytes;
        ULONG_PTR tag = 0;
        OVERLAPPED *done = NULL, *ov = VirtualAlloc(NULL, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        void *data = VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if (!ov || !data || ReadFile(file, data, SIZE, NULL, ov) || GetLastError() != ERROR_IO_PENDING ||
            !VirtualFree(data, 0, MEM_RELEASE) || (i % 2 && !VirtualFree(ov, 0, MEM_RELEASE)))
            return 9;
        GetQueuedCompletionStatus(port, &bytes, &tag, &done, 5000);
        if (done != ov || tag != key || !empty() || (i % 2 == 0 && !VirtualFree(ov, 0, MEM_RELEASE)))
            return 10;
    }
    return 0;
}

static DWORD WINAPI collect(void *arg) {
    SetEvent(ready);
    return receive(INFINITE) == arg;
}

static DWORD WINAPI issue(void *arg) {
    return submit((unsigned)(uintptr_t)arg, 5, LONGS / 2, NULL);
}

static unsigned threads(void) {
    for (unsigned i = 0; i < 10; ++i) {
        // The thread that waits for the packet is suspended when it comes.
        HANDLE waiter = run(collect, &reads[0]);
        if (!waiter || WaitForSingleObject(ready, 5000))
            return 1;
        Sleep(i % 2);
        DWORD bytes;
        if (SuspendThread(waiter) || !submit(0, i, LONGS / 2, NULL) ||
            !GetOverlappedResult(file, &reads[0].ov, &bytes, TRUE) || WaitForSingleObject(waiter, 1) != WAIT_TIMEOUT ||
            ResumeThread(waiter) != 1 || !joined(waiter, 1))
            return 2;
        // The thread that asked for it is gone.
        HANDLE issuer = run(issue, (void *)1);
        if (receive(5000) != &reads[1] || !joined(issuer, 1))
            return 3;
        // Someone else waits, and this thread sleeps for another reason.
        waiter = run(collect, &reads[2]);
        if (!waiter || WaitForSingleObject(ready, 5000) || !submit(2, i, LONGS / 2, NULL) || !joined(waiter, 1))
            return 4;
    }
    return 0;
}

static unsigned callbacks(void) {
    // Packets signal the port itself.
    if (!submit(0, 1, LONGS / 2, NULL) || WaitForSingleObject(port, 5000) || receive(0) != &reads[0])
        return 1;
    if (!submit(0, 2, LONGS / 2, NULL) || MsgWaitForMultipleObjects(1, &port, FALSE, 5000, QS_ALLINPUT) ||
        receive(0) != &reads[0])
        return 2;
    HANDLE registration;
    if (!RegisterWaitForSingleObject(&registration, port, called, ready, INFINITE, WT_EXECUTEONLYONCE))
        return 3;
    // Every thread sleeps when the read ends, so only the read can start the callback.
    if (!submit(0, 3, LONGS / 2, NULL) || WaitForSingleObject(ready, 5000))
        return 4;
    if (receive(0) != &reads[0] || !UnregisterWaitEx(registration, INVALID_HANDLE_VALUE))
        return 5;

    // An alertable wait takes the callback and leaves the packet, or the other way.
    HANDLE plain = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    for (unsigned i = 0; i < 10; ++i) {
        static Read other;
        other.ov = (OVERLAPPED){0};
        other.count = 0;
        if (!submit(0, i, LONGS / 2, NULL) || !ReadFileEx(plain, memory + LONGS, 64, &other.ov, extended) ||
            SleepEx(5000, TRUE) != WAIT_IO_COMPLETION || other.count != 64 || memory[LONGS + 3] != 3 * 0x9e3779b1u ||
            receive(5000) != &reads[0])
            return 6;
        OVERLAPPED_ENTRY entry;
        ULONG n = 0;
        LONG apcs = 0;
        if (!submit(0, i, LONGS / 2, NULL) || !QueueUserAPC(apc, GetCurrentThread(), (ULONG_PTR)&apcs))
            return 7;
        while (!GetQueuedCompletionStatusEx(port, &entry, 1, &n, 5000, TRUE))
            if (GetLastError() != WAIT_IO_COMPLETION && !apcs)
                return 8;
        SleepEx(0, TRUE);
        if (n != 1 || entry.lpOverlapped != &reads[0].ov || !arrived(&reads[0]) || apcs != 1)
            return 9;
    }
    return CloseHandle(plain) ? 0 : 10;
}

// One packet per read tells what became of it, and nothing touches memory later.
static BOOL settled(unsigned count) {
    uint32_t done = 0;
    for (unsigned i = 0; i < count; ++i) {
        DWORD bytes = 1;
        ULONG_PTR tag = 0;
        OVERLAPPED *ov = NULL;
        BOOL ok = GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 5000);
        Read *r = (Read *)ov;
        if (!r || tag != key || done >> (r - reads) & 1)
            return FALSE;
        done |= 1u << (r - reads);
        if (ok ? !arrived(r)
               : GetLastError() != ERROR_OPERATION_ABORTED || bytes || (DWORD)r->ov.Internal != CANCELLED)
            return FALSE;
    }
    if (!empty())
        return FALSE;
    for (unsigned i = 0; i < count; ++i)
        reads[i].data[0] = reads[i].data[reads[i].count - 1] = 0x55555555;
    Sleep(1);
    for (unsigned i = 0; i < count; ++i)
        if (reads[i].data[0] != 0x55555555 || reads[i].data[reads[i].count - 1] != 0x55555555)
            return FALSE;
    return TRUE;
}

static DWORD WINAPI other_thread_cancels(void *arg) {
    // Only the reads of the calling thread end here, and it has none.
    return CancelIo(arg);
}

static unsigned cancels(void) {
    for (unsigned round = 0; round < 20; ++round) {
        for (unsigned i = 0; i < DEPTH; ++i)
            if (!submit(i, i, LONGS / (round % 4 + 1) - i, NULL))
                return 1;
        if (round % 5 == 4)
            Sleep(1);
        switch (round % 4) {
        case 0:
            if (!CancelIo(file))
                return 2;
            break;
        case 1:
            for (unsigned i = 0; i < DEPTH; ++i)
                if (!CancelIoEx(file, &reads[i].ov) && GetLastError() != ERROR_NOT_FOUND)
                    return 3;
            break;
        case 2:
            if (!CancelIoEx(file, NULL) && GetLastError() != ERROR_NOT_FOUND)
                return 4;
            break;
        default:
            // The next open file gets the same handle, and reads of its own.
            if (!CloseHandle(file) || !(file = open()))
                return 5;
        }
        if (!settled(DEPTH))
            return 6 + round % 4;
        if (!submit(0, round, LONGS / 2, NULL) || !joined(run(other_thread_cancels, file), 1) ||
            receive(5000) != &reads[0])
            return 10;
    }
    return 0;
}

// Every thread has a port of its own, so many wait for different reads at once.
static DWORD WINAPI crowded(void *arg) {
    uint32_t *data = arg;
    HANDLE own = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    HANDLE mine = CreateIoCompletionPort(own, NULL, (ULONG_PTR)arg, 0);
    if (own == INVALID_HANDLE_VALUE || !mine)
        return 0;
    for (unsigned i = 0; i < 100; ++i) {
        DWORD bytes = 0;
        ULONG_PTR tag = 0;
        OVERLAPPED ov = {.Offset = i * 4}, *out = NULL;
        uint32_t count = i % 4 ? 64 : LONGS / 8;
        data[count - 1] = 0;
        if (!ReadFile(own, data, count * 4, NULL, &ov) && GetLastError() != ERROR_IO_PENDING)
            return 0;
        if (!GetQueuedCompletionStatus(mine, &bytes, &tag, &out, i % 3 ? INFINITE : 5000) || out != &ov ||
            tag != (ULONG_PTR)arg || bytes != count * 4 || data[0] != i * 0x9e3779b1u ||
            data[count - 1] != (i + count - 1) * 0x9e3779b1u)
            return 0;
    }
    return CloseHandle(own) && CloseHandle(mine);
}

static unsigned crowds(void) {
    HANDLE all[DEPTH];
    for (unsigned i = 0; i < DEPTH; ++i)
        all[i] = run(crowded, memory + i * LONGS);
    for (unsigned i = 0; i < DEPTH; ++i)
        if (!joined(all[i], 1))
            return i + 1;
    return 0;
}

enum { PACKET, PACKET_LIMIT, LIST, LIST_ALERTABLE, RESULT, PORT, PORTS, PORT_OR_MESSAGE, KINDS };

static volatile LONG under_way, woken;
static uint64_t patience;

// Looks at memory without a single call.
static BOOL becomes(volatile void *word, LONG value) {
    for (uint64_t start = __rdtsc(); __rdtsc() - start < patience; _mm_pause())
        if (*(volatile LONG *)word == value)
            return TRUE;
    return FALSE;
}

static BOOL take(unsigned kind) {
    Read *r = &reads[0];
    HANDLE both[] = {never, port};
    OVERLAPPED_ENTRY list[2];
    ULONG n = 0;
    DWORD bytes;
    switch (kind) {
    case PACKET:
    case PACKET_LIMIT:
        return receive(kind == PACKET ? INFINITE : 50000) == r;
    case LIST:
    case LIST_ALERTABLE:
        return GetQueuedCompletionStatusEx(port, list, 2, &n, INFINITE, kind == LIST_ALERTABLE) && n == 1 &&
               list[0].lpOverlapped == &r->ov && arrived(r);
    case RESULT:
        // Only a read that is under way has one to wait for.
        while (!under_way)
            _mm_pause();
        return GetOverlappedResult(file, &r->ov, &bytes, TRUE) && receive(0) == r;
    case PORT:
        return WaitForSingleObject(port, INFINITE) == WAIT_OBJECT_0 && receive(0) == r;
    case PORTS:
        return WaitForMultipleObjects(2, both, FALSE, INFINITE) == WAIT_OBJECT_0 + 1 && receive(0) == r;
    default:
        return MsgWaitForMultipleObjectsEx(2, both, INFINITE, QS_ALLINPUT, MWMO_ALERTABLE) == WAIT_OBJECT_0 + 1 &&
               receive(0) == r;
    }
}

static DWORD WINAPI taker(void *kind) {
    SetEvent(ready);
    BOOL ok = take((unsigned)(uintptr_t)kind);
    InterlockedIncrement(&woken);
    return ok;
}

// Whoever sleeps or ends would look after the others too, so all of them stay here
// until the last one is awake.
static DWORD WINAPI meet(void *unused) {
    (void)unused;
    SetEvent(ready);
    Read *r = receive(INFINITE);
    InterlockedIncrement(&woken);
    return r && becomes(&woken, DEPTH);
}

static HANDLE taking(unsigned kind) {
    HANDLE thread = run(taker, (void *)(uintptr_t)kind);
    return thread && !WaitForSingleObject(ready, 5000) ? thread : NULL;
}

// Nothing but the read itself can wake who waits for it. This thread makes no call
// after it has asked for the read, and the others sleep for ever.
static unsigned quiet(void) {
    uint64_t start = __rdtsc();
    Sleep(20);
    patience = (__rdtsc() - start) * 500;
    for (unsigned i = 0; i < 16 * KINDS; ++i) {
        unsigned kind = i % KINDS;
        BOOL suspended = i / KINDS & 1;
        under_way = woken = 0;
        HANDLE thread = taking(kind);
        if (!thread)
            return 1;
        // Some may still be on their way to sleep.
        if (i / KINDS % 8 < 6)
            Sleep(1);
        if ((suspended && SuspendThread(thread)) || !submit(0, i, LONGS / 2, NULL))
            return 2;
        under_way = 1;
        if (suspended && (!becomes(&reads[0].ov.Internal, 0) || woken || ResumeThread(thread) != 1))
            return 3;
        if (!becomes(&woken, 1))
            return 16 + kind * 2 + suspended;
        if (!joined(thread, 1))
            return 4;
    }
    // The first packet is for the last thread that came, the next one for the other.
    for (unsigned i = 0; i < 20; ++i) {
        HANDLE first = taking(i % 4);
        Sleep(1);
        HANDLE last = taking(i % 3);
        Sleep(1);
        BOOL dies = i & 1;
        if (!first || !last || SuspendThread(dies ? last : first))
            return 5;
        for (LONG turn = woken = 0; turn < 2 - dies; ++turn) {
            if (!submit(0, i, LONGS / 2, NULL) || !becomes(&reads[0].ov.Internal, 0))
                return 6;
            // A thread that dies before it takes its packet leaves it to the other one.
            if (dies ? !TerminateThread(last, 0) : turn && (woken != 1 || ResumeThread(first) != 1))
                return 7;
            if (!becomes(&woken, turn + 1) || !joined(turn || dies ? first : last, 1))
                return 8;
        }
        if (dies && !joined(last, 0))
            return 9;
    }
    // Every packet wakes a thread of its own, even if several reads end at once.
    for (unsigned i = 0; i < 10; ++i) {
        HANDLE all[DEPTH];
        woken = 0;
        for (unsigned k = 0; k < DEPTH; ++k)
            if (!(all[k] = run(meet, NULL)) || WaitForSingleObject(ready, 5000))
                return 10;
        Sleep(1);
        for (unsigned k = 0; k < DEPTH; ++k)
            if (!submit(k, k, LONGS / 2, NULL))
                return 11;
        if (!becomes(&woken, DEPTH))
            return 12;
        for (unsigned k = 0; k < DEPTH; ++k)
            if (!joined(all[k], 1))
                return 13;
    }
    // A callback of the pool starts too.
    for (unsigned i = 0; i < 10; ++i) {
        HANDLE registration;
        woken = 0;
        if (!RegisterWaitForSingleObject(&registration, port, counted, (void *)&woken, INFINITE, WT_EXECUTEONLYONCE) ||
            !submit(0, i, LONGS / 2, NULL))
            return 14;
        if (!becomes(&woken, 1) || receive(0) != &reads[0] || !UnregisterWaitEx(registration, INVALID_HANDLE_VALUE))
            return 15;
    }
    return 0;
}

static DWORD WINAPI leave(void *unused) {
    (void)unused;
    for (unsigned i = 0; i < DEPTH; ++i)
        submit(i, i, LONGS - i, NULL);
    ExitProcess(0x45584954);
}

static BOOL asked(const WCHAR *word) {
    for (const WCHAR *line = GetCommandLineW(); *line; ++line) {
        unsigned n = 0;
        while (word[n] && line[n] == word[n])
            ++n;
        if (!word[n])
            return TRUE;
    }
    return FALSE;
}

uint64_t entry(void) {
    memory = VirtualAlloc(NULL, DEPTH * SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    never = CreateEventW(NULL, FALSE, FALSE, NULL);
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    if (!memory || !ready || !never || !port || !(file = open()))
        return 1;
    HANDLE sleeper = run(idle, NULL);
    if (!sleeper)
        return 2;
    if (asked(L"stuck") || asked(L"limit")) {
        // Nobody waits for the packet, and nobody will ever set the event.
        if (!submit(0, 0, LONGS, NULL))
            return 3;
        return WaitForSingleObject(never, asked(L"stuck") ? INFINITE : 60000);
    }
    if (asked(L"exit")) {
        // Another thread ends the program while this one waits for more than will come.
        if (!run(leave, NULL))
            return 5;
        for (;;)
            receive(INFINITE);
    }
    unsigned (*const parts[])(void) = {waits, callbacks, cancels, crowds, results, threads, quiet};
    unsigned count = asked(L"serial") ? 4 : 7;
    for (unsigned i = 0; i < count; ++i) {
        unsigned failed = parts[i]();
        if (failed)
            return (i + 1) << 8 | failed;
    }
    // Some are still under way when the program ends.
    for (unsigned i = 0; i < DEPTH; ++i)
        if (!submit(i, i, LONGS - i, NULL))
            return 4;
    return 0x52454144;
}
