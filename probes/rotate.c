#include <stdint.h>
#include <windows.h>

enum { count = 120000 };
static volatile DWORD finished;

static uint64_t check(uint64_t value) {
    uint64_t result;
    __asm__ volatile(
        "movq %1, %%xmm2\n"
        "mov $%c2, %%eax\n"
        "1: pause\n"
        "sub $1, %%eax\n"
        "jnz 1b\n"
        "movq %%xmm2, %0"
        : "=r" (result)
        : "r" (value), "i" (count)
        : "eax", "xmm2", "cc", "memory");
    return result;
}

static DWORD WINAPI worker(void *arg) {
    DWORD tid = GetCurrentThreadId();
    if (check(0x1020304050607080ULL) == 0x1020304050607080ULL &&
        tid == GetCurrentThreadId() && tid != (uintptr_t)arg) finished = 1;
    return 0;
}

uint64_t entry(void) {
    DWORD tid = GetCurrentThreadId();
    HANDLE thread = CreateThread(NULL, 0, worker, (void *)(uintptr_t)tid, 0, NULL);
    if (!thread || check(0x123456789abcdef0ULL) != 0x123456789abcdef0ULL) return 1;
    if (WaitForSingleObject(thread, INFINITE) != WAIT_OBJECT_0 || !CloseHandle(thread)) return 2;
    return finished && tid == GetCurrentThreadId() ? 0x53574150 : 3;
}
