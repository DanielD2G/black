// The processors as CPU sets: one entry for each that the rest of Windows
// counts, and the choice of a thread and of the process among them.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

_Static_assert(sizeof(SYSTEM_CPU_SET_INFORMATION) == 32, "entry of a CPU set");

static BYTE sets[64 * 32 + 8], cores[16384];
static ULONG ids[64], got[65];
static HANDLE go, chosen;

static DWORD WINAPI wait(void *unused) {
    (void)unused;
    WaitForSingleObject(go, INFINITE);
    return GetCurrentProcessorNumber();
}

static int count_of(DWORD_PTR mask) {
    int n = 0;
    for (; mask; mask &= mask - 1) n++;
    return n;
}

uint64_t WINAPI entry(void) {
    SYSTEM_INFO system;
    GetSystemInfo(&system);
    HANDLE self = GetCurrentProcess(), thread = GetCurrentThread();
    ULONG size = 0, again = 0;
    SetLastError(0);
    CHECK(!GetSystemCpuSetInformation(NULL, 0, &size, self, 0) && GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(size == system.dwNumberOfProcessors * sizeof(SYSTEM_CPU_SET_INFORMATION) && size <= sizeof sets - 8);
    SetLastError(0);
    sets[0] = 0x77;
    CHECK(!GetSystemCpuSetInformation((void *)sets, size - 1, &again, self, 0));
    CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER && again == size && sets[0] == 0x77);
    CHECK(!GetSystemCpuSetInformation((void *)sets, size, &again, self, 1) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(!GetSystemCpuSetInformation((void *)sets, size, &again, (HANDLE)(uintptr_t)0x1234568, 0) &&
          GetLastError() == ERROR_INVALID_HANDLE);
    sets[size] = 0x77;
    CHECK(GetSystemCpuSetInformation((void *)sets, size, &again, NULL, 0) && again == size);
    CHECK(GetSystemCpuSetInformation((void *)sets, sizeof sets, &again, self, 0) && again == size && sets[size] == 0x77);

    DWORD length = sizeof cores;
    CHECK(GetLogicalProcessorInformationEx(RelationProcessorCore, (void *)cores, &length));
    const BYTE *core = cores;
    DWORD_PTR all = 0;
    ULONG n = 0;
    for (const BYTE *p = sets; p < sets + size; n++) {
        const SYSTEM_CPU_SET_INFORMATION *set = (const void *)p;
        CHECK(set->Size == sizeof *set && set->Type == CpuSetInformation);
        CHECK(set->CpuSet.Group == 0 && set->CpuSet.NumaNodeIndex == 0 && !set->CpuSet.AllFlags);
        CHECK(set->CpuSet.LogicalProcessorIndex < system.dwNumberOfProcessors);
        for (ULONG i = 0; i < n; i++) CHECK(ids[i] != set->CpuSet.Id);
        ids[n] = set->CpuSet.Id;
        // The core with this processor is as fast as this says.
        const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX *info = (const void *)core;
        CHECK(core < cores + length && info->Relationship == RelationProcessorCore);
        DWORD_PTR mask = info->Processor.GroupMask[0].Mask, bit = (DWORD_PTR)1 << set->CpuSet.LogicalProcessorIndex;
        CHECK(mask & bit && !(all & bit) && info->Processor.EfficiencyClass == set->CpuSet.EfficiencyClass);
        CHECK(set->CpuSet.CoreIndex <= set->CpuSet.LogicalProcessorIndex);
        all |= bit;
        if (!(mask & ~all)) core += info->Size;
        p += set->Size;
    }
    CHECK(all == system.dwActiveProcessorMask && count_of(all) == (int)n);

    // Nothing is chosen until somebody does.
    ULONG needed = 9, last = n - 1;
    CHECK(GetThreadSelectedCpuSets(thread, NULL, 0, &needed) && needed == 0);
    needed = 9;
    CHECK(GetProcessDefaultCpuSets(self, NULL, 0, &needed) && needed == 0);
    CHECK(SetThreadSelectedCpuSets(thread, &ids[last], 1));
    CHECK(GetThreadSelectedCpuSets(thread, got, 65, &needed) && needed == 1 && got[0] == ids[last]);
    CHECK(GetCurrentProcessorNumber() == ((SYSTEM_CPU_SET_INFORMATION *)sets)[last].CpuSet.LogicalProcessorIndex);
    CHECK(GetProcessDefaultCpuSets(self, NULL, 0, &needed) && needed == 0);
    CHECK(SetThreadSelectedCpuSets(thread, ids, n));
    needed = 0;
    CHECK(!GetThreadSelectedCpuSets(thread, NULL, 0, &needed) && GetLastError() == ERROR_INSUFFICIENT_BUFFER && needed == n);
    got[0] = 5;
    if (n > 1) CHECK(!GetThreadSelectedCpuSets(thread, got, n - 1, &needed) && GetLastError() == ERROR_INSUFFICIENT_BUFFER && got[0] == 5);
    CHECK(GetThreadSelectedCpuSets(thread, got, n, &needed) && needed == n);
    for (ULONG i = 0; i < n; i++) CHECK(got[i] == ids[i]);
    ULONG none = 0xffff;
    CHECK(!SetThreadSelectedCpuSets(thread, &none, 1) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(GetThreadSelectedCpuSets(thread, got, n, &needed) && needed == n);
    CHECK(SetThreadSelectedCpuSets(thread, NULL, 0) && GetThreadSelectedCpuSets(thread, NULL, 0, &needed) && !needed);

    // The process decides for its threads that did not, also for the new ones.
    CHECK(SetProcessDefaultCpuSets(self, &ids[last], 1));
    CHECK(GetProcessDefaultCpuSets(self, got, 1, &needed) && needed == 1 && got[0] == ids[last]);
    CHECK(GetThreadSelectedCpuSets(thread, NULL, 0, &needed) && !needed);
    CHECK((go = CreateEventW(NULL, TRUE, FALSE, NULL)) && (chosen = CreateThread(NULL, 0, wait, NULL, 0, NULL)));
    CHECK(SetThreadSelectedCpuSets(chosen, ids, 1));
    CHECK(GetThreadSelectedCpuSets(chosen, got, 1, &needed) && needed == 1 && got[0] == ids[0]);
    CHECK(SetThreadSelectedCpuSets(chosen, NULL, 0) && SetEvent(go));
    DWORD number = 99;
    CHECK(!WaitForSingleObject(chosen, INFINITE) && GetExitCodeThread(chosen, &number) && number == last);
    HANDLE limited = OpenThread(SYNCHRONIZE, FALSE, GetCurrentThreadId());
    CHECK(limited && !SetThreadSelectedCpuSets(limited, ids, 1) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(!GetThreadSelectedCpuSets(limited, NULL, 0, &needed) && GetLastError() == ERROR_ACCESS_DENIED);
    HANDLE weak = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    CHECK(weak && !SetProcessDefaultCpuSets(weak, NULL, 0) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(GetProcessDefaultCpuSets(weak, got, 1, &needed) && needed == 1);
    CHECK(GetSystemCpuSetInformation((void *)sets, sizeof sets, &again, weak, 0));
    CHECK(SetProcessDefaultCpuSets(self, NULL, 0) && GetProcessDefaultCpuSets(self, NULL, 0, &needed) && !needed);
    CHECK(!GetThreadSelectedCpuSets((HANDLE)(uintptr_t)0x1234568, NULL, 0, &needed) && GetLastError() == ERROR_INVALID_HANDLE);
    return 0x43505531;
}
