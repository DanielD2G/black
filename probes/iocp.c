#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>

static HANDLE port, gate;
static OVERLAPPED first, second, write_op, read_op;
static const ULONG_PTR tag = 0x123456789abcdef0ULL;

static DWORD WINAPI worker(void *unused) {
    (void)unused;
    if (WaitForSingleObject(gate, 5000) != WAIT_OBJECT_0)
        return 1;
    return PostQueuedCompletionStatus(port, 17, tag, &second) ? 0 : 2;
}

static BOOL receive(DWORD bytes, ULONG_PTR key, OVERLAPPED *ov, DWORD timeout) {
    OVERLAPPED *out = NULL;
    DWORD n = 0;
    ULONG_PTR cookie = 0;
    return GetQueuedCompletionStatus(port, &n, &cookie, &out, timeout) &&
           n == bytes && cookie == key && out == ov;
}

uint64_t entry(void) {
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    if (!port)
        return 1;
    OVERLAPPED *out = &first;
    DWORD n = 0;
    ULONG_PTR cookie = 0;
    if (GetQueuedCompletionStatus(port, &n, &cookie, &out, 0) || out || GetLastError() != WAIT_TIMEOUT)
        return 2;
    if (!PostQueuedCompletionStatus(port, 42, tag, &first) ||
        !PostQueuedCompletionStatus(port, 19, tag + 1, NULL) ||
        !receive(42, tag, &first, 0) || !receive(19, tag + 1, NULL, 0))
        return 3;

    gate = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    if (!gate || !thread || !SetEvent(gate) || !receive(17, tag, &second, 5000) ||
        WaitForSingleObject(thread, 5000) != WAIT_OBJECT_0 || !CloseHandle(thread) || !CloseHandle(gate))
        return 4;

    HANDLE file = CreateFileW(L"C:\\Users\\Player\\AppData\\Local\\Temp\\black-iocp.tmp",
                              GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_NEW,
                              FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OVERLAPPED, NULL);
    if (file == INVALID_HANDLE_VALUE || CreateIoCompletionPort(file, port, tag, 0) != port)
        return 5;
    DWORD request[6] = {1}, response[88];
    n = 42;
    if (DeviceIoControl(file, 0x90448, request, sizeof(request), response, sizeof(response), &n, NULL) ||
        GetLastError() != ERROR_INVALID_FUNCTION || n != 0)
        return 11;
    OVERLAPPED query = {0};
    USHORT compression = 42;
    if (!DeviceIoControl(file, 0x9003c, NULL, 0, &compression, sizeof(compression), &n, &query) ||
        n != 2 || compression != 0 || !receive(2, tag, &query, 0))
        return 12;
    uint32_t data = 0x70636f69, result = 0;
    if ((!WriteFile(file, &data, sizeof(data), &n, &write_op) && GetLastError() != ERROR_IO_PENDING) ||
        !receive(4, tag, &write_op, 5000))
        return 6;
    if ((!ReadFile(file, &result, sizeof(result), &n, &read_op) && GetLastError() != ERROR_IO_PENDING) ||
        !receive(4, tag, &read_op, 5000) || result != data)
        return 7;

    if (!PostQueuedCompletionStatus(port, 10, tag, &first) ||
        !PostQueuedCompletionStatus(port, 20, tag + 1, &second))
        return 8;
    OVERLAPPED_ENTRY packets[2];
    ULONG count = 0;
    if (!GetQueuedCompletionStatusEx(port, packets, 2, &count, 0, FALSE) || count != 2 ||
        packets[0].lpOverlapped != &first || packets[0].lpCompletionKey != tag ||
        packets[0].dwNumberOfBytesTransferred != 10 || packets[1].lpOverlapped != &second ||
        packets[1].lpCompletionKey != tag + 1 || packets[1].dwNumberOfBytesTransferred != 20)
        return 9;
    if (!CloseHandle(file) || !CloseHandle(port))
        return 10;
    return 0x494f4350;
}
