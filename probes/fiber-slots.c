#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static void *root, *child;
static DWORD slot;
static volatile DWORD count, released;
static void WINAPI cleanup(void *p) { released += (DWORD)(uintptr_t)p; }
static DWORD WINAPI worker(void *p) {
    return !FlsGetValue(slot) && FlsSetValue(slot, p) ? 0 : 1;
}
static void WINAPI fiber(void *p) {
    volatile DWORD saved = 36;
    if (p == &slot && GetCurrentFiber() == child && GetFiberData() == p &&
        !FlsGetValue(slot) && FlsSetValue(slot, (void *)2)) count = 1;
    SwitchToFiber(root);
    if (count == 1 && saved == 36 && FlsGetValue(slot) == (void *)2) count = 2;
    SwitchToFiber(root);
}

uint64_t entry(void) {
    CHECK(!IsThreadAFiber() && !ConvertFiberToThread() && GetLastError() == ERROR_ALREADY_THREAD);
    slot = FlsAlloc(cleanup);
    CHECK(slot != FLS_OUT_OF_INDEXES && FlsSetValue(slot, (void *)1));
    HMODULE fibers = LoadLibraryExW(L"api-ms-win-core-fibers-l1-1-2", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    CHECK(fibers && fibers == GetModuleHandleW(L"kernelbase.dll"));
    void *(WINAPI *get_value)(DWORD) = (void *)GetProcAddress(fibers, "FlsGetValue2");
    CHECK(get_value);
    SetLastError(123);
    CHECK(get_value(slot) == (void *)1 && GetLastError() == 123);
    CHECK(FreeLibrary(fibers));
    root = ConvertThreadToFiberEx(&root, FIBER_FLAG_FLOAT_SWITCH);
    CHECK(root && IsThreadAFiber() && GetCurrentFiber() == root && GetFiberData() == &root);
    CHECK(!ConvertThreadToFiber(NULL) && GetLastError() == ERROR_ALREADY_FIBER);
    child = CreateFiberEx(0, 0, 0, fiber, &slot);
    CHECK(child);
    SwitchToFiber(child);
    CHECK(count == 1 && FlsGetValue(slot) == (void *)1);
    SwitchToFiber(child);
    CHECK(count == 2 && !released);
    DeleteFiber(child);
    CHECK(released == 2 && ConvertFiberToThread() && !IsThreadAFiber());
    HANDLE t = CreateThread(NULL, 0, worker, (void *)4, 0, NULL);
    CHECK(t && WaitForSingleObject(t, 2000) == WAIT_OBJECT_0 && CloseHandle(t));
    CHECK(released == 6 && FlsGetValue(slot) == (void *)1);
    CHECK(FlsFree(slot) && released == 7);
    CHECK(!FlsSetValue(slot, &root) && GetLastError() == ERROR_INVALID_PARAMETER);
    return 0x464c5331;
}
