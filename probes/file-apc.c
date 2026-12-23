#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
static DWORD owner;
static OVERLAPPED ov;
static volatile DWORD calls;
static void CALLBACK completed(DWORD error, DWORD bytes, OVERLAPPED *which) {
    if (!error && bytes == 4 && which == &ov && GetCurrentThreadId() == owner) ++calls;
}
static void NTAPI native(void *a, void *b, void *c) {
    if (a == &ov && b == &owner && c == (void *)0x123456789abcdef0ULL) ++calls;
}
typedef LONG (NTAPI *queue_fn)(HANDLE, void (NTAPI *)(void *, void *, void *), void *, void *, void *);
uint64_t entry(void) {
    owner = GetCurrentThreadId();
    HANDLE f = CreateFileW(L"async.tmp", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS,
                           FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE, NULL);
    CHECK(f != INVALID_HANDLE_VALUE);
    DWORD src = 0x13579bdf, dst = 0, n;
    ov.hEvent = (HANDLE)0xdeadbeef;
    CHECK(!ReadFileEx(f, &dst, 4, NULL, completed) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(WriteFileEx(f, &src, 4, &ov, completed) && !calls);
    CHECK(SleepEx(0, FALSE) == 0 && !calls);
    CHECK(SleepEx(0, TRUE) == WAIT_IO_COMPLETION && calls == 1);
    CHECK(ReadFileEx(f, &dst, 4, &ov, completed) && calls == 1);
    CHECK(SleepEx(0, TRUE) == WAIT_IO_COMPLETION && calls == 2 && src == dst);
    CHECK(GetOverlappedResult(f, &ov, &n, FALSE) && n == 4);
    CHECK(!CancelIoEx(f, &ov) && GetLastError() == ERROR_NOT_FOUND);
    HANDLE port = CreateIoCompletionPort(f, NULL, 0x12345678, 1);
    CHECK(port && !ReadFileEx(f, &dst, 4, &ov, completed) && GetLastError() == ERROR_INVALID_PARAMETER);
    ov.hEvent = NULL;
    CHECK(ReadFile(f, &dst, 4, NULL, &ov));
    OVERLAPPED *result;
    ULONG_PTR key;
    CHECK(GetQueuedCompletionStatus(port, &n, &key, &result, 1000) && n == 4 && key == 0x12345678 && result == &ov);
    CHECK(!GetQueuedCompletionStatus(port, &n, &key, &result, 0) && GetLastError() == WAIT_TIMEOUT && !result);
    CHECK(CloseHandle(port) && CloseHandle(f));
    queue_fn queue = (void *)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtQueueApcThread");
    CHECK(queue && !queue(GetCurrentThread(), native, &ov, &owner, (void *)0x123456789abcdef0ULL));
    CHECK(SleepEx(0, TRUE) == WAIT_IO_COMPLETION && calls == 3);
    return 0x41504346;
}
