// A program may have tens of thousands of events and semaphores at once, and each is still
// its own.
#include <stdint.h>
#include <windows.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define COUNT 20000

static HANDLE objects[COUNT];

static DWORD WINAPI waiter(void *arg) {
    return WaitForSingleObject(arg, INFINITE);
}

static int signal(DWORD i) {
    return i % 2 ? SetEvent(objects[i]) : ReleaseSemaphore(objects[i], 1, NULL);
}

static int all(DWORD count) {
    for (DWORD i = 0; i < count; ++i) {
        objects[i] = i % 2 ? CreateEventW(NULL, FALSE, FALSE, NULL) : CreateSemaphoreW(NULL, 0, 1, NULL);
        CHECK(objects[i]);
    }
    // Two handles of one object would take the signal from each other.
    for (DWORD i = 0; i < count; ++i) CHECK(signal(i));
    for (DWORD i = 0; i < count; ++i) CHECK(WaitForSingleObject(objects[i], 0) == WAIT_OBJECT_0);
    for (DWORD i = 0; i < count; ++i) CHECK(WaitForSingleObject(objects[i], 0) == WAIT_TIMEOUT);
    HANDLE thread = CreateThread(NULL, 0, waiter, objects[count - 1], 0, NULL);
    DWORD code;
    CHECK(thread && WaitForSingleObject(thread, 20) == WAIT_TIMEOUT && signal(count - 1));
    CHECK(WaitForSingleObject(thread, INFINITE) == WAIT_OBJECT_0);
    CHECK(GetExitCodeThread(thread, &code) && code == WAIT_OBJECT_0 && CloseHandle(thread));
    for (DWORD i = 0; i < count; ++i) CHECK(CloseHandle(objects[i]));
    CHECK(!SetEvent(objects[count - 1]) && GetLastError() == ERROR_INVALID_HANDLE);
    return 0;
}

int WINAPI entry(void) {
    int line = all(5000);
    if (!line) line = all(COUNT);
    if (!line) line = all(100);
    return line ? line : 0x4f424a53;
}
