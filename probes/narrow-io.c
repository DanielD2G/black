// The routine that ends a read or a write gets the structure of the program:
// what is behind it, and the event, which these calls leave to the program. That
// structure also says when an I/O ends that nobody asks about.
#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define TAG 0x7a6b5c4d

struct request {
    int before;
    OVERLAPPED ov;
    int tag;
    DWORD error, bytes;
    volatile LONG done;
};

static void CALLBACK finished(DWORD error, DWORD bytes, OVERLAPPED *ov) {
    struct request *r = CONTAINING_RECORD(ov, struct request, ov);
    if (r->before != TAG || r->tag != TAG || ov->hEvent != (HANDLE)r) return;
    if (ov->Internal != 0 || ov->InternalHigh != bytes) return;
    r->error = error;
    r->bytes = bytes;
    InterlockedIncrement(&r->done);
}

// Starts the next read with the same structure, as a stream does.
static HANDLE stream;
static uint32_t words[4];
static volatile LONG reads;
static void CALLBACK next(DWORD error, DWORD bytes, OVERLAPPED *ov) {
    struct request *r = CONTAINING_RECORD(ov, struct request, ov);
    if (error || bytes != 4 || r->before != TAG || r->tag != TAG) return;
    ov->Offset += 4;
    if (++reads < 4) ReadFileEx(stream, &words[reads], 4, ov, next);
}

static DWORD WINAPI play(void *parameter) {
    struct request r = {.before = TAG, .tag = TAG};
    (void)parameter;
    if (!ReadFileEx(stream, &words[0], 4, &r.ov, next)) return 1;
    while (reads < 4 && SleepEx(1000, TRUE) == WAIT_IO_COMPLETION) {}
    return reads != 4 || r.ov.Offset != 16;
}

static HANDLE shared(DWORD creation) {
    return CreateFileW(L"narrow-io.lock", GENERIC_READ | GENERIC_WRITE,
                       FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, creation,
                       FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE, NULL);
}

static BOOL waits(HANDLE file, OVERLAPPED *ov) {
    return !LockFileEx(file, LOCKFILE_EXCLUSIVE_LOCK, 0, 4, 0, ov) && GetLastError() == ERROR_IO_PENDING &&
           !HasOverlappedIoCompleted(ov);
}

// A lock that waits ends inside a call that has nothing to do with its structure.
static int later(void) {
    HANDLE one = shared(CREATE_ALWAYS), two = shared(OPEN_EXISTING), event = CreateEventW(NULL, TRUE, FALSE, NULL);
    CHECK(one != INVALID_HANDLE_VALUE && two != INVALID_HANDLE_VALUE && event);
    OVERLAPPED held = {0}, next = {.hEvent = event};
    DWORD bytes = 1;
    CHECK(LockFileEx(one, LOCKFILE_EXCLUSIVE_LOCK, 0, 4, 0, &held));
    CHECK(waits(two, &next));
    CHECK(!GetOverlappedResult(two, &next, &bytes, FALSE) && GetLastError() == ERROR_IO_INCOMPLETE);
    CHECK(UnlockFileEx(one, 0, 4, 0, &held));
    CHECK(HasOverlappedIoCompleted(&next) && !next.Internal);
    CHECK(GetOverlappedResult(two, &next, &bytes, FALSE) && !bytes);
    CHECK(WaitForSingleObject(event, 0) == WAIT_OBJECT_0);
    // The same structure again, and now nobody gets the lock.
    CHECK(waits(one, &held) && CancelIo(one));
    CHECK(held.Internal == 0xc0000120);
    CHECK(!GetOverlappedResult(one, &held, &bytes, TRUE) && GetLastError() == ERROR_OPERATION_ABORTED);
    return !(CloseHandle(one) && CloseHandle(two) && CloseHandle(event));
}

uint64_t entry(void) {
    HANDLE file = CreateFileW(L"narrow-io.tmp", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS,
                              FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    static struct request requests[4];
    static const uint32_t source[4] = {0x13579bdf, 0x02468ace, 0x89abcdef, 0x01234567};
    uint32_t target[4] = {0};
    for (int i = 0; i < 4; ++i) {
        requests[i].before = requests[i].tag = TAG;
        requests[i].ov.hEvent = &requests[i];
        requests[i].ov.Offset = 4 * i;
        CHECK(WriteFileEx(file, &source[i], 4, &requests[i].ov, finished));
    }
    while (SleepEx(1000, TRUE) == WAIT_IO_COMPLETION && !requests[3].done) {}
    for (int i = 0; i < 4; ++i) CHECK(requests[i].done == 1 && !requests[i].error && requests[i].bytes == 4);
    // Two at once, and one that runs into the end of the file.
    requests[0].ov.Offset = 8;
    requests[1].ov.Offset = 0;
    CHECK(ReadFileEx(file, &target[2], 8, &requests[0].ov, finished));
    CHECK(ReadFileEx(file, &target[0], 8, &requests[1].ov, finished));
    while (SleepEx(1000, TRUE) == WAIT_IO_COMPLETION && !(requests[0].done == 2 && requests[1].done == 2)) {}
    CHECK(requests[0].done == 2 && requests[0].bytes == 8);
    CHECK(requests[1].done == 2 && requests[1].bytes == 8);
    for (int i = 0; i < 4; ++i) CHECK(target[i] == source[i]);
    DWORD bytes = 0;
    CHECK(GetOverlappedResult(file, &requests[1].ov, &bytes, FALSE) && bytes == 8);
    CHECK(requests[1].ov.hEvent == &requests[1] && requests[1].ov.Offset == 0);
    stream = file;
    HANDLE thread = CreateThread(NULL, 0, play, NULL, 0, NULL);
    DWORD code = 1;
    CHECK(thread && WaitForSingleObject(thread, 10000) == WAIT_OBJECT_0 && GetExitCodeThread(thread, &code) && !code);
    for (int i = 0; i < 4; ++i) CHECK(words[i] == source[i]);
    CHECK(CloseHandle(thread) && CloseHandle(file));
    int line = later();
    return line ? line : 0x33320014;
}
