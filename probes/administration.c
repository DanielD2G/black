#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <evntrace.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static ULONG WINAPI callback(WMIDPREQUESTCODE code, PVOID data, PULONG n, PVOID buf) {
    (void)code; (void)data; (void)n; (void)buf;
    return ERROR_SUCCESS;
}

static DWORD WINAPI restore(void *token) {
    TOKEN_PRIVILEGES priv, old;
    DWORD len = 0;
    priv.PrivilegeCount = 1;
    priv.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    CHECK(LookupPrivilegeValueA(NULL, SE_CHANGE_NOTIFY_NAME, &priv.Privileges[0].Luid));
    CHECK(AdjustTokenPrivileges(token, FALSE, &priv, sizeof old, &old, &len));
    CHECK(old.PrivilegeCount == 1 && !(old.Privileges[0].Attributes & SE_PRIVILEGE_ENABLED));
    CHECK(GetLastError() == ERROR_SUCCESS);
    SetLastError(42);
    return 0;
}

uint64_t entry(void) {
    HANDLE token, ro;
    TOKEN_PRIVILEGES priv, old;
    DWORD len = 0;
    priv.PrivilegeCount = 1;
    priv.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    LUID *id = &priv.Privileges[0].Luid;
    CHECK(!LookupPrivilegeValueA("other", SE_DEBUG_NAME, id) && GetLastError() == RPC_S_SERVER_UNAVAILABLE);
    CHECK(!LookupPrivilegeValueA(0, "NoSuchPrivilege", id) && GetLastError() == ERROR_NO_SUCH_PRIVILEGE);
    CHECK(LookupPrivilegeValueA(NULL, "sedebugprivilege", id) && id->LowPart == 20 && !id->HighPart);
    CHECK(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &ro));
    CHECK(!AdjustTokenPrivileges(ro, FALSE, &priv, 0, 0, 0) && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES, &token));
    CHECK(AdjustTokenPrivileges(token, FALSE, &priv, sizeof old, &old, &len));
    CHECK(GetLastError() == ERROR_NOT_ALL_ASSIGNED && old.PrivilegeCount == 0 && len == 4);
    CHECK(LookupPrivilegeValueW(0, L"SeChangeNotifyPrivilege", id) && id->LowPart == 23);
    priv.Privileges[0].Attributes = 0;
    CHECK(!AdjustTokenPrivileges(token, FALSE, &priv, 4, &old, &len));
    CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER && len == sizeof old);
    CHECK(AdjustTokenPrivileges(token, FALSE, &priv, sizeof old, &old, &len));
    CHECK(GetLastError() == ERROR_SUCCESS && old.PrivilegeCount == 1 && (old.Privileges[0].Attributes & 2));
    SetLastError(77);
    HANDLE worker = CreateThread(NULL, 0, restore, token, 0, NULL);
    CHECK(worker && WaitForSingleObject(worker, INFINITE) == WAIT_OBJECT_0 && GetLastError() == 77);
    DWORD code;
    CHECK(GetExitCodeThread(worker, &code) && !code && CloseHandle(worker));
    CHECK(AdjustTokenPrivileges(token, FALSE, &priv, sizeof old, &old, &len));
    CHECK(old.PrivilegeCount == 1 && (old.Privileges[0].Attributes & SE_PRIVILEGE_ENABLED));
    CHECK(AdjustTokenPrivileges(token, FALSE, &old, 0, 0, 0) && GetLastError() == ERROR_SUCCESS);
    CHECK(CloseHandle(token) && CloseHandle(ro));
    CHECK(!AdjustTokenPrivileges(token, TRUE, NULL, 0, 0, 0) && GetLastError() == ERROR_INVALID_HANDLE);
    SC_HANDLE mgr = OpenSCManagerW(NULL, NULL, SC_MANAGER_CONNECT);
    CHECK(mgr && !OpenServiceW(mgr, L"NoService", SERVICE_QUERY_STATUS));
    CHECK(GetLastError() == ERROR_SERVICE_DOES_NOT_EXIST);
    SERVICE_STATUS status;
    CHECK(!QueryServiceStatus(mgr, &status) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(!QueryServiceConfigW(mgr, NULL, 0, &len) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(CloseServiceHandle(mgr) && !CloseServiceHandle(mgr) && GetLastError() == ERROR_INVALID_HANDLE);
    GUID guid = {0};
    TRACEHANDLE trace = 0;
    TRACE_GUID_REGISTRATION reg = {&guid, NULL};
    CHECK(!RegisterTraceGuidsW(callback, NULL, &guid, 1, &reg, NULL, NULL, &trace));
    CHECK(trace && reg.RegHandle && GetTraceLoggerHandle(NULL) == (TRACEHANDLE)-1);
    CHECK(!GetTraceEnableFlags(trace) && GetTraceEnableLevel(trace) == TRACE_LEVEL_VERBOSE);
    CHECK(TraceEvent(trace, NULL) == ERROR_CALL_NOT_IMPLEMENTED);
    CHECK(!UnregisterTraceGuids(trace) && UnregisterTraceGuids(trace) == ERROR_INVALID_HANDLE);
    return 0x41444d31;
}
