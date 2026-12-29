// What a program says about one of its threads, and what it reads back.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

_Static_assert(sizeof(THREAD_POWER_THROTTLING_STATE) == 12 && sizeof(MEMORY_PRIORITY_INFORMATION) == 4, "sizes");

static HANDLE go;

static DWORD WINAPI wait(void *unused) {
    (void)unused;
    return WaitForSingleObject(go, INFINITE);
}

uint64_t WINAPI entry(void) {
    HANDLE self = GetCurrentThread(), other;
    CHECK((go = CreateEventW(NULL, TRUE, FALSE, NULL)) && (other = CreateThread(NULL, 0, wait, NULL, 0, NULL)));
    MEMORY_PRIORITY_INFORMATION memory = {0};
    CHECK(GetThreadInformation(self, ThreadMemoryPriority, &memory, sizeof memory));
    CHECK(memory.MemoryPriority == MEMORY_PRIORITY_NORMAL);
    for (ULONG i = 0; i <= MEMORY_PRIORITY_NORMAL; i++) {
        memory.MemoryPriority = i;
        CHECK(SetThreadInformation(other, ThreadMemoryPriority, &memory, sizeof memory));
        memory.MemoryPriority = 77;
        CHECK(GetThreadInformation(other, ThreadMemoryPriority, &memory, sizeof memory) && memory.MemoryPriority == i);
    }
    memory.MemoryPriority = MEMORY_PRIORITY_LOW;
    CHECK(SetThreadInformation(other, ThreadMemoryPriority, &memory, sizeof memory));
    CHECK(GetThreadInformation(self, ThreadMemoryPriority, &memory, sizeof memory));
    CHECK(memory.MemoryPriority == MEMORY_PRIORITY_NORMAL);
    memory.MemoryPriority = 6;
    CHECK(!SetThreadInformation(other, ThreadMemoryPriority, &memory, sizeof memory) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(!SetThreadInformation(other, ThreadMemoryPriority, &memory, 8) && GetLastError() == ERROR_BAD_LENGTH);
    CHECK(!GetThreadInformation(other, ThreadMemoryPriority, &memory, 2) && GetLastError() == ERROR_BAD_LENGTH);
    CHECK(GetThreadInformation(other, ThreadMemoryPriority, &memory, sizeof memory) && memory.MemoryPriority == MEMORY_PRIORITY_LOW);

    // Fast, slow, and as the system likes.
    static const ULONG states[][2] = {{1, 0}, {1, 1}, {0, 0}};
    THREAD_POWER_THROTTLING_STATE power;
    for (int i = 0; i < 3; i++) {
        power.Version = THREAD_POWER_THROTTLING_CURRENT_VERSION;
        power.ControlMask = states[i][0];
        power.StateMask = states[i][1];
        CHECK(SetThreadInformation(self, ThreadPowerThrottling, &power, sizeof power));
        power.ControlMask = power.StateMask = 9;
        CHECK(GetThreadInformation(self, ThreadPowerThrottling, &power, sizeof power));
        CHECK(power.Version == 1 && power.ControlMask == states[i][0] && power.StateMask == states[i][1]);
    }
    static const THREAD_POWER_THROTTLING_STATE wrong[] = {{0, 1, 1}, {2, 1, 1}, {1, 2, 0}, {1, 0, 1}};
    for (int i = 0; i < 4; i++) {
        power = wrong[i];
        CHECK(!SetThreadInformation(self, ThreadPowerThrottling, &power, sizeof power) && GetLastError() == ERROR_INVALID_PARAMETER);
    }
    CHECK(!SetThreadInformation(self, ThreadPowerThrottling, &power, 4) && GetLastError() == ERROR_BAD_LENGTH);

    // A thread may only opt itself out of the rules for dynamic code.
    DWORD code = 5;
    CHECK(GetThreadInformation(self, ThreadDynamicCodePolicy, &code, sizeof code) && code == 0);
    code = THREAD_DYNAMIC_CODE_ALLOW;
    CHECK(SetThreadInformation(self, ThreadDynamicCodePolicy, &code, sizeof code));
    CHECK(!SetThreadInformation(other, ThreadDynamicCodePolicy, &code, sizeof code) && GetLastError() == ERROR_INVALID_PARAMETER);
    code = 0;
    CHECK(GetThreadInformation(self, ThreadDynamicCodePolicy, &code, sizeof code) && code == THREAD_DYNAMIC_CODE_ALLOW);

    LONG base = 0;
    CHECK(SetThreadPriority(self, THREAD_MODE_BACKGROUND_BEGIN));
    CHECK(GetThreadInformation(self, ThreadAbsoluteCpuPriority, &base, sizeof base) && base == 4);
    CHECK(GetThreadInformation(self, ThreadMemoryPriority, &memory, sizeof memory) && memory.MemoryPriority == MEMORY_PRIORITY_VERY_LOW);
    CHECK(!SetThreadPriority(self, THREAD_MODE_BACKGROUND_BEGIN) && GetLastError() == ERROR_THREAD_MODE_ALREADY_BACKGROUND);
    CHECK(SetThreadPriority(self, THREAD_MODE_BACKGROUND_END));
    CHECK(GetThreadInformation(self, ThreadAbsoluteCpuPriority, &base, sizeof base) && base == 8);
    CHECK(GetThreadInformation(self, ThreadMemoryPriority, &memory, sizeof memory) && memory.MemoryPriority == MEMORY_PRIORITY_NORMAL);
    CHECK(!SetThreadPriority(self, THREAD_MODE_BACKGROUND_END) && GetLastError() == ERROR_THREAD_MODE_NOT_BACKGROUND);
    CHECK(!SetThreadPriority(other, THREAD_MODE_BACKGROUND_BEGIN));
    CHECK(!SetThreadPriority(self, 77) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(GetThreadPriority(self) == THREAD_PRIORITY_NORMAL);
    CHECK(SetThreadPriority(self, THREAD_PRIORITY_ABOVE_NORMAL));
    memory.MemoryPriority = MEMORY_PRIORITY_LOW;
    CHECK(SetThreadInformation(self, ThreadMemoryPriority, &memory, sizeof memory));
    CHECK(SetThreadPriority(self, THREAD_MODE_BACKGROUND_BEGIN) && SetThreadPriority(self, THREAD_MODE_BACKGROUND_END));
    CHECK(GetThreadPriority(self) == THREAD_PRIORITY_ABOVE_NORMAL);
    CHECK(GetThreadInformation(self, ThreadMemoryPriority, &memory, sizeof memory) && memory.MemoryPriority == MEMORY_PRIORITY_LOW);

    CHECK(GetThreadInformation(other, ThreadAbsoluteCpuPriority, &base, sizeof base) && base == 8);
    CHECK(SetThreadPriority(other, THREAD_PRIORITY_HIGHEST));
    CHECK(GetThreadInformation(other, ThreadAbsoluteCpuPriority, &base, sizeof base) && base == 10);
    CHECK(SetThreadPriority(other, THREAD_PRIORITY_TIME_CRITICAL));
    CHECK(GetThreadInformation(other, ThreadAbsoluteCpuPriority, &base, sizeof base) && base == 15);
    CHECK(SetThreadPriority(other, THREAD_PRIORITY_IDLE));
    CHECK(GetThreadInformation(other, ThreadAbsoluteCpuPriority, &base, sizeof base) && base == 1);

    CHECK(!SetThreadInformation(self, ThreadInformationClassMax, &code, sizeof code) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(!GetThreadInformation(self, ThreadInformationClassMax, &code, sizeof code) && GetLastError() == ERROR_INVALID_PARAMETER);
    HANDLE bad = (HANDLE)(uintptr_t)0x1234568, limited = OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_LIMITED_INFORMATION, FALSE, GetCurrentThreadId());
    CHECK(!SetThreadInformation(bad, ThreadMemoryPriority, &memory, sizeof memory) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(limited && !SetThreadInformation(limited, ThreadMemoryPriority, &memory, sizeof memory) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(!GetThreadInformation(limited, ThreadMemoryPriority, &memory, sizeof memory) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(SetEvent(go) && !WaitForSingleObject(other, INFINITE) && CloseHandle(other));
    return 0x54484931;
}
