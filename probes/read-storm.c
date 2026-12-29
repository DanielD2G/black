// Threads that read, post, cancel, close files, wait in every way, and suspend or kill
// each other, all at random. Every packet has to arrive exactly once and with the right
// data, and nobody may be left asleep. tools/check-reads makes the file, whose 32-bit
// words hold their own index times 0x9e3779b1.
#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>
#include <x86intrin.h>

#define LONGS 262144u
#define ROOM 65536u
#define ISSUERS 4
#define DEPTH 8
#define RECEIVERS 5
#define POSTS 100000u
#define CANCELLED 0xc0000120

enum { READ = 100, POST, LAST };

typedef struct {
    OVERLAPPED ov;
    volatile LONG busy, cancelled;
    uint32_t first, count;
    uint32_t *data;
} Slot;

static HANDLE port, never, ping, pong, receivers[RECEIVERS], victim;
static Slot slots[ISSUERS][DEPTH];
static uint8_t *seen;
static volatile LONG stop, posts;
// The line of the first check that failed.
static volatile LONG failure;

static BOOL check(BOOL ok, LONG line) {
    if (!ok)
        InterlockedCompareExchange(&failure, line, 0);
    return ok;
}
#define CHECK(ok) check(ok, __LINE__)

static BOOL over(void) {
    return stop || failure;
}

static uint32_t seeded(void *arg) {
    return ((uint32_t)__rdtsc() ^ (uint32_t)(uintptr_t)arg * 0x9e3779b1u) | 1;
}

static uint32_t any(uint32_t *seed, uint32_t limit) {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    return *seed % limit;
}

// Often without a call, so that nobody finds by chance what is due to someone else.
static void rest(uint32_t *seed) {
    uint32_t way = any(seed, 4);
    if (!way)
        Sleep(any(seed, 3));
    else
        for (uint32_t n = any(seed, 1u << (3 + 3 * way)); n--;)
            _mm_pause();
}

static BOOL arrived(const Slot *s) {
    for (uint32_t i = 0; i < s->count; i += i + 509 < s->count ? 509 : 1)
        if (s->data[i] != (s->first + i) * 0x9e3779b1u)
            return FALSE;
    return !s->ov.Internal && s->ov.InternalHigh == s->count * 4;
}

// Returns TRUE for the packet that ends a thread.
static BOOL received(DWORD bytes, ULONG_PTR key, OVERLAPPED *ov, DWORD error) {
    if (key == LAST)
        return TRUE;
    if (key == POST) {
        uint32_t id = (uint32_t)(uintptr_t)ov;
        CHECK(!error && id < POSTS && bytes == id * 3 && !__atomic_exchange_n(&seen[id], 1, __ATOMIC_SEQ_CST));
        return FALSE;
    }
    Slot *s = (Slot *)ov;
    if (!CHECK(key == READ && s >= slots[0] && s < slots[ISSUERS]))
        return FALSE;
    if (error)
        CHECK(error == ERROR_OPERATION_ABORTED && s->cancelled && !bytes && (DWORD)ov->Internal == CANCELLED);
    else
        CHECK(bytes == s->count * 4 && arrived(s));
    CHECK(InterlockedExchange(&s->busy, 0) == 1);
    return FALSE;
}

static HANDLE open(void) {
    HANDLE h = CreateFileW(L"reads.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED,
                           NULL);
    CHECK(h != INVALID_HANDLE_VALUE && CreateIoCompletionPort(h, port, READ, 0) == port);
    return h;
}

static void cancelled(Slot *mine) {
    for (unsigned i = 0; i < DEPTH; ++i)
        mine[i].cancelled = 1;
}

static DWORD WINAPI issue(void *arg) {
    Slot *mine = arg;
    uint32_t seed = seeded(arg);
    HANDLE file = open(), event = CreateEventW(NULL, TRUE, FALSE, NULL);
    while (!over()) {
        Slot *s = &mine[any(&seed, DEPTH)];
        if (s->busy) {
            rest(&seed);
            continue;
        }
        unsigned way = any(&seed, 16);
        s->count = any(&seed, 8) ? 16 + any(&seed, 4000) : 20000 + any(&seed, 44000);
        s->first = any(&seed, LONGS - s->count);
        s->data[0] = s->data[s->count - 1] = 0;
        s->ov = (OVERLAPPED){.Offset = s->first * 4};
        // The low bit asks for no packet.
        if (way < 2)
            s->ov.hEvent = (HANDLE)((ULONG_PTR)event | way);
        s->cancelled = 0;
        s->busy = 1;
        if (!CHECK(ReadFile(file, s->data, s->count * 4, NULL, &s->ov) || GetLastError() == ERROR_IO_PENDING))
            break;
        DWORD bytes = 0;
        switch (way) {
        case 0:
            CHECK(!WaitForSingleObject(event, 20000));
            break;
        case 1:
            CHECK(!WaitForSingleObject(event, 20000) && arrived(s));
            s->busy = 0;
            break;
        case 2:
        case 3:
            CHECK(GetOverlappedResult(file, &s->ov, &bytes, TRUE) && bytes == s->count * 4);
            break;
        case 4:
            while (!GetOverlappedResultEx(file, &s->ov, &bytes, any(&seed, 3), FALSE))
                if (!CHECK(GetLastError() == WAIT_TIMEOUT || GetLastError() == ERROR_IO_INCOMPLETE))
                    break;
            break;
        case 5:
            while (*(volatile ULONG_PTR *)&s->ov.Internal == STATUS_PENDING)
                _mm_pause();
            break;
        case 6:
            s->cancelled = 1;
            CHECK(CancelIoEx(file, &s->ov) || GetLastError() == ERROR_NOT_FOUND);
            CHECK(GetOverlappedResult(file, &s->ov, &bytes, TRUE) || GetLastError() == ERROR_OPERATION_ABORTED);
            break;
        case 7:
            cancelled(mine);
            CHECK(CancelIo(file));
            break;
        case 8:
            // The next file often gets the same handle.
            if (!any(&seed, 4)) {
                cancelled(mine);
                CHECK(CloseHandle(file));
                file = open();
            }
        }
    }
    for (unsigned i = 0; i < DEPTH; ++i)
        for (unsigned turn = 0; mine[i].busy && !failure; ++turn) {
            CHECK(turn < 20000);
            Sleep(1);
        }
    return CloseHandle(file) && CloseHandle(event);
}

static DWORD WINAPI receive(void *arg) {
    static const DWORD limits[] = {INFINITE, INFINITE, INFINITE, 5000, 30, 3, 1, 0};
    uint32_t seed = seeded(arg);
    for (;;) {
        DWORD ms = limits[any(&seed, 8)], error, bytes = 0;
        ULONG_PTR key = 0;
        OVERLAPPED *ov = NULL;
        BOOL alertable = any(&seed, 2);
        switch (any(&seed, 8)) {
        case 0:
            error = WaitForSingleObject(port, ms == INFINITE ? 50 : ms);
            CHECK(error == WAIT_OBJECT_0 || error == WAIT_TIMEOUT);
            break;
        case 1:
            error = MsgWaitForMultipleObjectsEx(1, &port, ms == INFINITE ? 50 : ms, QS_ALLINPUT,
                                                alertable ? MWMO_ALERTABLE : 0);
            CHECK(error == WAIT_OBJECT_0 || error == WAIT_TIMEOUT || (alertable && error == WAIT_IO_COMPLETION));
            break;
        case 2:
        case 3:
        case 4:
            error = GetQueuedCompletionStatus(port, &bytes, &key, &ov, ms) ? 0 : GetLastError();
            if (error && !ov)
                CHECK(error == WAIT_TIMEOUT && ms != INFINITE);
            else if (received(bytes, key, ov, error))
                return 1;
            break;
        default: {
            OVERLAPPED_ENTRY list[5];
            ULONG n = 0;
            if (!GetQueuedCompletionStatusEx(port, list, 1 + any(&seed, 5), &n, ms, alertable)) {
                error = GetLastError();
                CHECK(error == WAIT_TIMEOUT ? ms != INFINITE : alertable && error == WAIT_IO_COMPLETION);
                break;
            }
            CHECK(n);
            unsigned last = 0;
            for (ULONG i = 0; i < n; ++i)
                last += received(list[i].dwNumberOfBytesTransferred, list[i].lpCompletionKey, list[i].lpOverlapped,
                                 (DWORD)list[i].Internal == CANCELLED ? ERROR_OPERATION_ABORTED
                                                                      : (DWORD)list[i].Internal);
            if (last) {
                // The others need theirs.
                while (--last)
                    PostQueuedCompletionStatus(port, 0, LAST, NULL);
                return 1;
            }
        }
        }
    }
}

// The results are not on the stack, so that whoever kills this thread sees if it had a packet.
// A 32-bit program only gets them when the call returns, so there nobody kills it.
#define KILL (sizeof(void *) == 8)
static OVERLAPPED nothing;
static volatile LONG waiting;
static struct {
    DWORD bytes;
    ULONG_PTR key;
    OVERLAPPED *volatile ov;
} got;

static DWORD WINAPI fall(void *unused) {
    (void)unused;
    for (;;) {
        got.ov = &nothing;
        InterlockedExchange(&waiting, 1);
        BOOL ok = GetQueuedCompletionStatus(port, &got.bytes, &got.key, (OVERLAPPED **)&got.ov, INFINITE);
        InterlockedExchange(&waiting, 0);
        if (received(got.bytes, got.key, got.ov, ok ? 0 : GetLastError()))
            return 1;
    }
}

static DWORD WINAPI post(void *arg) {
    uint32_t seed = seeded(arg);
    while (!over() && posts < (LONG)POSTS - 4) {
        for (uint32_t n = any(&seed, 4); n--; ++posts)
            CHECK(PostQueuedCompletionStatus(port, posts * 3, POST, (OVERLAPPED *)(uintptr_t)posts));
        rest(&seed);
    }
    return 1;
}

static VOID CALLBACK apc(ULONG_PTR unused) {
    (void)unused;
}

static DWORD WINAPI meddle(void *arg) {
    uint32_t seed = seeded(arg);
    while (!over()) {
        HANDLE thread = receivers[any(&seed, RECEIVERS)];
        switch (any(&seed, 4)) {
        case 0:
            CHECK(QueueUserAPC(apc, thread, 0));
            break;
        case 1:
            CHECK(SuspendThread(thread) == 0);
            rest(&seed);
            CHECK(ResumeThread(thread) == 1);
            break;
        default:
            CHECK(SuspendThread(victim) == 0);
            rest(&seed);
            if (!KILL || !waiting || any(&seed, 2)) {
                CHECK(ResumeThread(victim) == 1);
                break;
            }
            CHECK(TerminateThread(victim, 0) && !WaitForSingleObject(victim, 20000) && CloseHandle(victim));
            waiting = 0;
            if (got.ov != &nothing) {
                BOOL aborted = got.key == READ && (DWORD)got.ov->Internal == CANCELLED;
                received(got.bytes, got.key, got.ov, aborted ? ERROR_OPERATION_ABORTED : 0);
            }
            CHECK((victim = CreateThread(NULL, 0, fall, NULL, 0, NULL)) != NULL);
        }
        rest(&seed);
    }
    return 1;
}

// These two wake each other without help from the dispatcher.
static DWORD WINAPI play(void *first) {
    HANDLE mine = first ? ping : pong, other = first ? pong : ping;
    while (!over()) {
        SetEvent(other);
        CHECK(!WaitForSingleObject(mine, 20000) || over());
    }
    SetEvent(other);
    return 1;
}

static DWORD WINAPI idle(void *unused) {
    (void)unused;
    return WaitForSingleObject(never, INFINITE);
}

static HANDLE run(LPTHREAD_START_ROUTINE proc, void *arg) {
    return CreateThread(NULL, 0, proc, arg, 0, NULL);
}

static BOOL joined(HANDLE thread) {
    DWORD code;
    return !WaitForSingleObject(thread, 20000) && GetExitCodeThread(thread, &code) && code == 1;
}

uint64_t entry(void) {
    uint32_t *memory = VirtualAlloc(NULL, ISSUERS * DEPTH * ROOM * 4, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    seen = VirtualAlloc(NULL, POSTS, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    never = CreateEventW(NULL, FALSE, FALSE, NULL);
    ping = CreateEventW(NULL, FALSE, FALSE, NULL);
    pong = CreateEventW(NULL, FALSE, FALSE, NULL);
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    if (!memory || !seen || !never || !ping || !pong || !port)
        return 1;
    for (unsigned i = 0; i < ISSUERS * DEPTH; ++i)
        slots[i / DEPTH][i % DEPTH].data = memory + i * ROOM;
    HANDLE others[ISSUERS + 4];
    unsigned count = 0;
    run(idle, NULL);
    for (unsigned i = 0; i < RECEIVERS; ++i)
        receivers[i] = run(receive, &receivers[i]);
    victim = run(fall, NULL);
    for (unsigned i = 0; i < ISSUERS; ++i)
        others[count++] = run(issue, slots[i]);
    others[count++] = run(post, seen);
    others[count++] = run(play, NULL);
    others[count++] = run(play, &ping);
    others[count++] = run(meddle, &victim);
    Sleep(1000);
    stop = 1;
    for (unsigned i = count; i--;)
        if (!joined(others[i]))
            return 0xdead0000 | i << 16 | failure;
    for (unsigned i = 0; i <= RECEIVERS; ++i)
        PostQueuedCompletionStatus(port, 0, LAST, NULL);
    for (unsigned i = 0; i <= RECEIVERS; ++i)
        if (!joined(i < RECEIVERS ? receivers[i] : victim))
            return 0xdeae0000 | i << 16 | failure;
    for (LONG i = 0; i < posts; ++i)
        CHECK(seen[i]);
    CHECK(WaitForSingleObject(port, 0) == WAIT_TIMEOUT);
    return failure ? 0xbad0000 | failure : 0x53544f52;
}
