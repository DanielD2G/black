// The waits, the timer and the handles of ntdll, and the interrupt time of kernel32. Imported by
// name, as a program does that never asks whether they are there.
#define WIN32_LEAN_AND_MEAN
#define WIN32_NO_STATUS
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <winternl.h>
#include <realtimeapiset.h>
#undef WIN32_NO_STATUS
#include <ntstatus.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define PART(x) do { unsigned line = (x); if (line) return line; } while (0)

NTSTATUS NTAPI NtDelayExecution(BOOLEAN alertable, const LARGE_INTEGER *time);
NTSTATUS NTAPI NtSetTimerResolution(ULONG wanted, BOOLEAN set, ULONG *current);

// Everything in units of 100 ns.
#define MS 10000
static int64_t counter(void) {
    LARGE_INTEGER now, rate;
    QueryPerformanceCounter(&now);
    QueryPerformanceFrequency(&rate);
    return now.QuadPart / rate.QuadPart * 10000000 + now.QuadPart % rate.QuadPart * 10000000 / rate.QuadPart;
}
static int64_t date(void) {
    ULARGE_INTEGER now;
    GetSystemTimePreciseAsFileTime((FILETIME *)&now);
    return (int64_t)now.QuadPart;
}

static int called;
static void CALLBACK apc(ULONG_PTR value) { called += (int)value; }
static DWORD WINAPI interrupt(void *sleeper) {
    Sleep(20);
    return QueueUserAPC(apc, sleeper, 10) != 0;
}

static unsigned waits(void) {
    LARGE_INTEGER time;
    // Below zero it is for how long, above it is until when.
    time.QuadPart = -30 * MS;
    int64_t start = counter();
    CHECK(NtDelayExecution(FALSE, &time) == STATUS_SUCCESS && counter() - start >= 29 * MS);
    time.QuadPart = date() + 30 * MS;
    CHECK(NtDelayExecution(FALSE, &time) == STATUS_SUCCESS && date() >= time.QuadPart - MS);
    // What has passed is not waited for. Nor is the null time, which only lets others run.
    time.QuadPart = date() - 3600000LL * MS;
    start = counter();
    CHECK(NtDelayExecution(FALSE, &time) == STATUS_SUCCESS);
    time.QuadPart = 0;
    CHECK(NT_SUCCESS(NtDelayExecution(FALSE, &time)) && counter() - start < 5000 * MS);
    CHECK(NtDelayExecution(FALSE, NULL) == STATUS_ACCESS_VIOLATION);

    // Only a wait that asks for it is cut short by the callbacks of its thread.
    CHECK(QueueUserAPC(apc, GetCurrentThread(), 1));
    time.QuadPart = -MS;
    CHECK(NtDelayExecution(FALSE, &time) == STATUS_SUCCESS && called == 0);
    time.QuadPart = -20000LL * MS;
    start = counter();
    CHECK(NtDelayExecution(TRUE, &time) == STATUS_USER_APC && called == 1);
    HANDLE self;
    CHECK(DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &self, 0, FALSE, DUPLICATE_SAME_ACCESS));
    HANDLE other = CreateThread(NULL, 0, interrupt, self, 0, NULL);
    CHECK(other && NtDelayExecution(TRUE, &time) == STATUS_USER_APC && called == 11);
    CHECK(counter() - start < 15000 * MS && WaitForSingleObject(other, 5000) == WAIT_OBJECT_0 && CloseHandle(other));
    // The least of all numbers is for ever, as in Sleep(INFINITE).
    time.QuadPart = INT64_MIN;
    other = CreateThread(NULL, 0, interrupt, self, 0, NULL);
    CHECK(other && NtDelayExecution(TRUE, &time) == STATUS_USER_APC && called == 21);
    CHECK(WaitForSingleObject(other, 5000) == WAIT_OBJECT_0 && CloseHandle(other) && CloseHandle(self));
    time.QuadPart = -MS;
    CHECK(NtDelayExecution(TRUE, &time) == STATUS_SUCCESS && called == 21);
    return 0;
}

static unsigned resolution(void) {
    ULONG slowest = 0, fastest = 0, now = 0, set = 0;
    CHECK(NtQueryTimerResolution(&slowest, &fastest, &now) == STATUS_SUCCESS);
    CHECK(fastest && fastest <= now && now <= slowest && fastest < slowest);
    CHECK(NtSetTimerResolution(fastest, FALSE, &set) == STATUS_TIMER_RESOLUTION_NOT_SET);
    CHECK(NtSetTimerResolution(fastest, TRUE, &set) == STATUS_SUCCESS && set == fastest);
    CHECK(NtQueryTimerResolution(&slowest, &fastest, &now) == STATUS_SUCCESS && now == fastest);
    CHECK(NtSetTimerResolution(fastest, FALSE, &set) == STATUS_SUCCESS && set >= fastest);
    CHECK(NtSetTimerResolution(fastest, FALSE, &set) == STATUS_TIMER_RESOLUTION_NOT_SET);
    // Another program may have asked for more than this one, never the other way around.
    CHECK(NtSetTimerResolution(slowest, TRUE, &set) == STATUS_SUCCESS && fastest <= set && set <= slowest);
    CHECK(NtSetTimerResolution(slowest, TRUE, NULL) == STATUS_ACCESS_VIOLATION);
    CHECK(NtQueryTimerResolution(&slowest, NULL, &now) == STATUS_ACCESS_VIOLATION);
    return 0;
}

static unsigned handles(void) {
    HANDLE read, write, file[5];
    CHECK(CreatePipe(&read, &write, NULL, 0));
    file[0] = CreateEventW(NULL, TRUE, FALSE, NULL);
    file[1] = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, NULL);
    file[2] = OpenProcess(PROCESS_QUERY_INFORMATION, FALSE, GetCurrentProcessId());
    file[3] = read;
    file[4] = write;
    SetLastError(1234);
    for (int i = 0; i < 5; ++i) {
        CHECK(file[i] && NtClose(file[i]) == STATUS_SUCCESS);
        CHECK(NtClose(file[i]) == STATUS_INVALID_HANDLE);
    }
    CHECK(NtClose(NULL) == STATUS_INVALID_HANDLE);
    // Only the functions above ntdll leave an error behind.
    CHECK(GetLastError() == 1234);
    return 0;
}

static unsigned interrupts(void) {
    ULONGLONG first, second, whole, fine;
    int64_t start = counter();
    CHECK(QueryUnbiasedInterruptTime(&first) && first);
    Sleep(50);
    CHECK(QueryUnbiasedInterruptTime(&second));
    // The clock behind it may tick every 15.6 ms.
    CHECK((int64_t)(second - first) >= 30 * MS && (int64_t)(second - first) <= counter() - start + 16 * MS);
    CHECK(!QueryUnbiasedInterruptTime(NULL));
    // Both count from the start of the system. The unbiased one leaves out the time asleep.
    ULONGLONG before = GetTickCount64();
    QueryInterruptTime(&whole);
    ULONGLONG after = GetTickCount64();
    CHECK(before <= whole / MS + 16 && whole / MS <= after + 16 && second <= whole);
    QueryInterruptTimePrecise(&fine);
    CHECK(whole <= fine);
    QueryUnbiasedInterruptTimePrecise(&fine);
    CHECK(second <= fine);
    return 0;
}

DWORD WINAPI entry(void) {
    PART(waits());
    PART(resolution());
    PART(handles());
    PART(interrupts());
    return 0x4e54434c;
}
