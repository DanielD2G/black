#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

static DWORD WINAPI worker(void *arg) {
    (void)arg;
    EXECUTION_STATE display = ES_CONTINUOUS | ES_DISPLAY_REQUIRED;
    CHECK(SetThreadExecutionState(display) == ES_CONTINUOUS);
    CHECK(SetThreadExecutionState(ES_SYSTEM_REQUIRED) == display);
    return 0;
}

uint64_t entry(void) {
    EXECUTION_STATE keep = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
    CHECK(SetThreadExecutionState(keep) == ES_CONTINUOUS);
    CHECK(SetThreadExecutionState(ES_DISPLAY_REQUIRED) == keep);
    CHECK(!SetThreadExecutionState(ES_CONTINUOUS | ES_USER_PRESENT));
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER);
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    CHECK(thread && WaitForSingleObject(thread, 5000) == WAIT_OBJECT_0);
    DWORD code = 1;
    CHECK(GetExitCodeThread(thread, &code) && !code && CloseHandle(thread));
    CHECK(SetThreadExecutionState(ES_CONTINUOUS) == keep);
    struct { SYSTEM_POWER_STATUS info; DWORD canary; } status = {.canary = 42};
    CHECK(GetSystemPowerStatus(&status.info) && status.canary == 42);
    CHECK(status.info.ACLineStatus == 255 && status.info.BatteryFlag == 255);
    CHECK(status.info.BatteryLifePercent == 255 && !status.info.SystemStatusFlag);
    CHECK(status.info.BatteryLifeTime == MAXDWORD && status.info.BatteryFullLifeTime == MAXDWORD);

    ULONG highest = 1;
    CHECK(GetNumaHighestNodeNumber(&highest) && highest == 0);
    DWORD count = GetActiveProcessorCount(0);
    CHECK(count > 0 && count <= 64);
    ULONGLONG mask = 0;
    CHECK(GetNumaNodeProcessorMask(0, &mask) && mask == (UINT64_MAX >> (64 - count)));
    CHECK(!GetNumaNodeProcessorMask(1, &mask) && GetLastError() == ERROR_INVALID_PARAMETER);
    GROUP_AFFINITY affinity = {.Group = 1};
    CHECK(GetNumaNodeProcessorMaskEx(0, &affinity) && !affinity.Group && affinity.Mask == mask);
    UCHAR node = 1;
    CHECK(GetNumaProcessorNode(count - 1, &node) && node == 0);
    CHECK(!GetNumaProcessorNode(count, &node) && node == 255 && GetLastError() == ERROR_INVALID_PARAMETER);
    PROCESSOR_NUMBER cpu;
    USHORT number = 1;
    GetCurrentProcessorNumberEx(&cpu);
    CHECK(GetNumaProcessorNodeEx(&cpu, &number) && !number);
    cpu.Group = 1;
    CHECK(!GetNumaProcessorNodeEx(&cpu, &number) && number == 65535);
    return 0x617705;
}
