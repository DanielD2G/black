#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    HANDLE process = GetCurrentProcess();
    BOOL member = TRUE;
    CHECK(IsProcessInJob(process, NULL, &member) && !member);
    HANDLE job = CreateJobObjectW(NULL, L"GuestJob");
    CHECK(job && !GetLastError());
    HANDLE query = OpenJobObjectA(JOB_OBJECT_QUERY, FALSE, "GuestJob");
    CHECK(query && query != job);
    CHECK(!AssignProcessToJobObject(query, process) && GetLastError() == ERROR_ACCESS_DENIED);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION info = {0};
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    info.BasicLimitInformation.ActiveProcessLimit = 1;
    CHECK(SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info, sizeof(info)));
    HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT association = {&member, port};
    CHECK(port && SetInformationJobObject(job, JobObjectAssociateCompletionPortInformation, &association, sizeof(association)));
    CHECK(AssignProcessToJobObject(job, process));
    DWORD message;
    ULONG_PTR key;
    OVERLAPPED *pid;
    CHECK(GetQueuedCompletionStatus(port, &message, &key, &pid, 0));
    CHECK(message == JOB_OBJECT_MSG_NEW_PROCESS && key == (ULONG_PTR)&member);
    CHECK((ULONG_PTR)pid == GetCurrentProcessId() && CloseHandle(port));
    CHECK(IsProcessInJob(process, query, &member) && member);
    CHECK(!AssignProcessToJobObject(job, process) && GetLastError() == ERROR_ACCESS_DENIED);
    DWORD n;
    JOBOBJECT_BASIC_LIMIT_INFORMATION limits;
    CHECK(QueryInformationJobObject(query, JobObjectBasicLimitInformation, &limits, sizeof(limits), &n));
    CHECK(n == sizeof(limits) && limits.ActiveProcessLimit == 1);
    JOBOBJECT_BASIC_PROCESS_ID_LIST list;
    CHECK(QueryInformationJobObject(job, JobObjectBasicProcessIdList, &list, sizeof(list), NULL));
    CHECK(list.NumberOfProcessIdsInList == 1 && list.ProcessIdList[0] == GetCurrentProcessId());
    CHECK(CloseHandle(job) && CloseHandle(query));
    CHECK(!IsProcessInJob(process, query, &member) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(IsProcessInJob(process, NULL, &member) && member);
    return 0x4a4f4231;
}
