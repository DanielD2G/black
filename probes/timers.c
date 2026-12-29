#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

uint64_t entry(void) {
    const DWORD high_resolution = 2;
    HANDLE timer = CreateWaitableTimerExW(NULL, NULL, high_resolution, TIMER_ALL_ACCESS);
    HANDLE manual = CreateWaitableTimerA(NULL, TRUE, "BlackTimer");
    HANDLE alias = OpenWaitableTimerW(SYNCHRONIZE, FALSE, L"BlackTimer");
    HANDLE handles[] = {manual, timer};
    LARGE_INTEGER now = {.QuadPart = 0}, later = {.QuadPart = -30000};
    LARGE_INTEGER future = {.QuadPart = -600000000};
    if (!timer || !manual || !alias || WaitForSingleObject(timer, 0) != WAIT_TIMEOUT)
        return 1;
    if (!SetWaitableTimerEx(timer, &later, 0, NULL, NULL, NULL, 0) ||
        WaitForMultipleObjects(2, handles, FALSE, INFINITE) != WAIT_OBJECT_0 + 1 ||
        WaitForSingleObject(timer, 0) != WAIT_TIMEOUT)
        return 2;
    if (!SetWaitableTimer(manual, &now, 0, NULL, NULL, FALSE) ||
        !CancelWaitableTimer(manual) || WaitForSingleObject(alias, 0) != WAIT_OBJECT_0 ||
        WaitForSingleObject(manual, 0) != WAIT_OBJECT_0)
        return 3;
    if (!SetWaitableTimer(manual, &future, 0, NULL, NULL, FALSE) ||
        WaitForSingleObject(alias, 0) != WAIT_TIMEOUT || !CancelWaitableTimer(manual) ||
        WaitForSingleObject(manual, 1) != WAIT_TIMEOUT)
        return 4;
    if (!SetWaitableTimer(timer, &now, 3, NULL, NULL, FALSE) ||
        !SetWaitableTimer(manual, &later, 0, NULL, NULL, FALSE) ||
        WaitForMultipleObjects(2, handles, TRUE, INFINITE) != WAIT_OBJECT_0 ||
        WaitForSingleObject(timer, INFINITE) != WAIT_OBJECT_0 ||
        !CancelWaitableTimer(timer))
        return 5;
    if (SetWaitableTimer(timer, &now, -1, NULL, NULL, FALSE) || GetLastError() != ERROR_INVALID_PARAMETER)
        return 6;
    if (!CloseHandle(timer) || !CloseHandle(manual) || !CloseHandle(alias))
        return 7;
    return 0x54494d45;
}
