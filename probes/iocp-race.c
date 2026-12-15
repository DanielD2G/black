#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

static const ULONG_PTR key = 0x123456789abcdef0ULL;

#ifdef IOCP_BENCH
uint64_t entry(void) {
    HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    uint64_t total = 0;
    if (!port)
        return 1;
    for (DWORD i = 0; i < 10000; i++) {
        DWORD bytes;
        ULONG_PTR tag;
        OVERLAPPED *ov;
        if (!PostQueuedCompletionStatus(port, i, key, (OVERLAPPED *)(uintptr_t)i) ||
            !GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 0) ||
            tag != key || (uintptr_t)ov != i || bytes != i)
            return 2;
        total += bytes;
    }
    return CloseHandle(port) ? total : 3;
}
#else
static HANDLE port, file, ready;
static OVERLAPPED ops[3];

static BOOL pending(OVERLAPPED *ov) {
    return !LockFileEx(file, LOCKFILE_EXCLUSIVE_LOCK, 0, 1, 0, ov) &&
           GetLastError() == ERROR_IO_PENDING;
}

static DWORD WINAPI cancel_other(void *arg) {
    if (!CancelIo(file) || !CancelIoEx(file, arg))
        return 1;
    return CancelIoEx(file, arg) || GetLastError() != ERROR_NOT_FOUND;
}

static DWORD WINAPI receive(void *arg) {
    DWORD bytes;
    ULONG_PTR tag;
    OVERLAPPED *ov;
    if (!SetEvent(ready) || !GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 5000) ||
        bytes > 1 || tag != key + bytes || ov != &ops[bytes])
        return 0;
    *(DWORD *)arg = bytes;
    return 1;
}

static BOOL joined(HANDLE thread, DWORD expected) {
    DWORD code;
    return thread && WaitForSingleObject(thread, 5000) == WAIT_OBJECT_0 &&
           GetExitCodeThread(thread, &code) && code == expected && CloseHandle(thread);
}

uint64_t entry(void) {
    const DWORD access = GENERIC_READ | GENERIC_WRITE;
    const DWORD share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    const WCHAR *path = L"iocp-race.tmp";
    HANDLE owner = CreateFileW(path, access, share, NULL, CREATE_NEW, 0, NULL);
    file = CreateFileW(path, access, share, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    port = CreateIoCompletionPort(file, NULL, key, 2);
    if (owner == INVALID_HANDLE_VALUE || file == INVALID_HANDLE_VALUE || !port ||
        !SetFileCompletionNotificationModes(file, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS))
        return 1;

    ops[1].Offset = 1;
    ops[2].Offset = 2;
    if (!LockFile(owner, 0, 0, 3, 0) || !pending(&ops[0]) || !pending(&ops[1]))
        return 2;
    if (!joined(CreateThread(NULL, 0, cancel_other, &ops[1], 0, NULL), 0) ||
        !UnlockFile(owner, 0, 0, 3, 0))
        return 3;
    OVERLAPPED_ENTRY entries[2];
    ULONG count;
    if (!GetQueuedCompletionStatusEx(port, entries, 2, &count, 0, FALSE) || count != 2 ||
        entries[0].lpOverlapped != &ops[1] || (DWORD)entries[0].Internal != 0xc0000120 ||
        entries[1].lpOverlapped != &ops[0] || entries[1].Internal ||
        entries[0].lpCompletionKey != key || entries[1].lpCompletionKey != key ||
        entries[0].dwNumberOfBytesTransferred || entries[1].dwNumberOfBytesTransferred)
        return 4;
    DWORD bytes;
    if (GetOverlappedResult(file, &ops[1], &bytes, FALSE) || GetLastError() != ERROR_OPERATION_ABORTED ||
        CancelIoEx(file, &ops[0]) || GetLastError() != ERROR_NOT_FOUND ||
        !GetOverlappedResult(file, &ops[0], &bytes, FALSE) || bytes ||
        !UnlockFileEx(file, 0, 1, 0, &ops[0]))
        return 5;

    HANDLE event = CreateEventW(NULL, TRUE, TRUE, NULL);
    ops[2].hEvent = (HANDLE)((ULONG_PTR)event | 1);
    if (!event || !LockFile(owner, 0, 0, 3, 0) || !pending(&ops[2]) ||
        WaitForSingleObject(event, 0) != WAIT_TIMEOUT || !CancelIo(file) ||
        WaitForSingleObject(event, 0) != WAIT_OBJECT_0 || !CloseHandle(event))
        return 6;
    ULONG_PTR tag;
    OVERLAPPED *ov;
    if (GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 0) || ov || GetLastError() != WAIT_TIMEOUT)
        return 7;
    if (!pending(&ops[0]) || !CloseHandle(file) ||
        GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 1000) ||
        GetLastError() != ERROR_OPERATION_ABORTED || ov != &ops[0] || tag != key || bytes ||
        !UnlockFile(owner, 0, 0, 3, 0) || !LockFile(owner, 0, 0, 3, 0) ||
        !CloseHandle(owner) || !DeleteFileW(path))
        return 8;

    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE threads[2];
    DWORD received[2] = {99, 99};
    for (unsigned i = 0; i < 2; ++i) {
        threads[i] = CreateThread(NULL, 0, receive, &received[i], 0, NULL);
        if (!threads[i] || WaitForSingleObject(ready, 5000) != WAIT_OBJECT_0)
            return 9;
    }
    if (!PostQueuedCompletionStatus(port, 0, key, &ops[0]) ||
        !PostQueuedCompletionStatus(port, 1, key + 1, &ops[1]) ||
        !joined(threads[0], 1) || !joined(threads[1], 1) || received[0] == received[1])
        return 10;
    if (GetQueuedCompletionStatus(port, &bytes, &tag, &ov, 0) || ov ||
        GetLastError() != WAIT_TIMEOUT || !CloseHandle(ready) || !CloseHandle(port))
        return 11;
    return 0x494f4352;
}
#endif
