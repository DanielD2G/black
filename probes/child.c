#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <winternl.h>
#include <stdlib.h>
#include <corecrt_startup.h>
#include <stdint.h>

#define TEST(x) do { if (!(x)) return __LINE__; } while (0)
static int same(const char *a, const char *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

static int same_w(const WCHAR *a, const WCHAR *b) {
    while (*a && *a == *b) { ++a; ++b; }
    return *a == *b;
}

static BOOL pass(const char *key, HANDLE handle) {
    char buffer[24];
    char *p = buffer + sizeof(buffer) - 1;
    *p = 0;
    uintptr_t n = (uintptr_t)handle;
    do {
        *--p = '0' + n % 10;
        n /= 10;
    } while (n);
    return SetEnvironmentVariableA(key, p);
}

static HANDLE receive(const char *key) {
    char buffer[24];
    if (!GetEnvironmentVariableA(key, buffer, sizeof(buffer))) return NULL;
    uintptr_t result = 0;
    for (char *p = buffer; *p; ++p) result = result * 10 + (*p - '0');
    return (HANDLE)result;
}

static DWORD sub(const char *line) {
    char buf[96];
    TEST(GetCurrentDirectoryA(sizeof(buf), buf) && same(buf, "C:\\Content"));
    TEST(GetCurrentProcessId() != 0 && GetCurrentProcessId() == GetProcessId(GetCurrentProcess()));
    TEST(GetCurrentThreadId() == GetThreadId(GetCurrentThread()));
    TEST(GetProcessIdOfThread(GetCurrentThread()) == GetCurrentProcessId());
    TEST(GetEnvironmentVariableA("marker", buf, sizeof(buf)));
    if (same(line, "alias.exe -custom")) {
        TEST(same(buf, "custom"));
        TEST(!GetEnvironmentVariableA("inherited", buf, sizeof(buf)));
        TEST(!GetEnvironmentVariableA("PROCESSOR_ARCHITECTURE", buf, sizeof(buf)));
        static const WCHAR path[] = L"C:\\Ship\\Child app.exe";
        static const WCHAR command[] = L"alias.exe -custom";
        WCHAR name[MAX_PATH];
        TEST(GetModuleFileNameW(NULL, name, MAX_PATH) == ARRAYSIZE(path) - 1 && same_w(name, path));
        TEST(same_w(GetCommandLineW(), command));
        PPEB peb;
        __asm__ volatile("movq %%gs:0x60, %0" : "=r"(peb));
        const RTL_USER_PROCESS_PARAMETERS *params = peb->ProcessParameters;
        TEST(params->ImagePathName.Length == sizeof(path) - sizeof(WCHAR) &&
             params->ImagePathName.MaximumLength >= sizeof(path) &&
             same_w(params->ImagePathName.Buffer, path));
        TEST(params->CommandLine.Length == sizeof(command) - sizeof(WCHAR) &&
             params->CommandLine.MaximumLength >= sizeof(command) &&
             same_w(params->CommandLine.Buffer, command));
        int count;
        WCHAR **parsed = CommandLineToArgvW(GetCommandLineW(), &count);
        TEST(parsed && count == 2 && same_w(parsed[0], L"alias.exe") && same_w(parsed[1], L"-custom"));
        TEST(!LocalFree(parsed));
        TEST(!_configure_narrow_argv(_crt_argv_unexpanded_arguments));
        TEST(!_configure_wide_argv(_crt_argv_unexpanded_arguments));
        char **args = *__p___argv();
        WCHAR **wide_args = *__p___wargv();
        TEST(*__p___argc() == 2 && args && wide_args);
        TEST(same(args[0], "alias.exe") && same(args[1], "-custom") && !args[2]);
        TEST(same_w(wide_args[0], L"alias.exe") && same_w(wide_args[1], L"-custom") && !wide_args[2]);
        TEST(same(*__p__pgmptr(), "C:\\Ship\\Child app.exe") && same_w(*__p__wpgmptr(), path));
        ExitProcess(0x7e11);
    }
    TEST(same(buf, "parent"));
    int wide = same_w(GetCommandLineW(), L"\"C:\\Ship\\Child app.exe\" --keep \"two words\" & raw \u03bb");
    if (wide || same(line, "\"C:\\Ship\\Child app.exe\" --keep \"two words\" & raw")) {
        TEST(GetEnvironmentVariableA("inherited", buf, sizeof(buf)) && same(buf, "yes"));
        TEST(SetEnvironmentVariableA("MARKER","shell"));
        DWORD flags;
        HANDLE local = receive("LOCAL_EVENT");
        TEST(local && !GetHandleInformation(local,&flags) && GetLastError()==ERROR_INVALID_HANDLE);
        return wide ? 0x51eb : 0x51ea;
    }
    TEST(same(line, "\"Child app.exe\" -inherited"));
    HANDLE ready = receive("READY"), permit = receive("PERMIT");
    TEST(ready && permit);
    DWORD flags;
    TEST(GetHandleInformation(ready,&flags) && flags == HANDLE_FLAG_INHERIT);
    TEST(SetEvent(ready));
    TEST(WaitForSingleObject(permit,3000)==WAIT_OBJECT_0);
    TEST(WaitForSingleObject(permit,0)==WAIT_TIMEOUT);
    TEST(CloseHandle(ready) && CloseHandle(permit));
    TEST(SetEnvironmentVariableA("MARKER", "changed"));
    return 0xb17d;
}

uint64_t entry(void) {
    const char *line = GetCommandLineA();
    char marker[16];
    if (GetEnvironmentVariableA("MARKER",marker,sizeof(marker))) return sub(line);
    STARTUPINFOW w = {.cb=sizeof(w)};
    STARTUPINFOA a = {.cb=sizeof(a)};
    PROCESS_INFORMATION pi;
    DWORD code;
    TEST(SetEnvironmentVariableA("MARKER", "parent"));
    TEST(SetEnvironmentVariableA("inherited", "yes"));
    WCHAR cmd[] = L"alias.exe -custom";
    WCHAR env[] = L"MARKER=custom\0";
    TEST(CreateProcessW(L"C:\\Ship\\Child app.exe",cmd,0,0,0,CREATE_UNICODE_ENVIRONMENT|CREATE_SUSPENDED,env,L"..\\Content",&w,&pi));
    TEST(GetProcessId(pi.hProcess)==pi.dwProcessId && pi.dwProcessId!=GetCurrentProcessId());
    TEST(GetThreadId(pi.hThread)==pi.dwThreadId && pi.dwThreadId!=GetCurrentThreadId());
    TEST(GetProcessIdOfThread(pi.hThread)==pi.dwProcessId);
    TEST(GetExitCodeProcess(pi.hProcess,&code) && code==STILL_ACTIVE);
    TEST(WaitForSingleObject(pi.hProcess,0)==WAIT_TIMEOUT);
    HANDLE copy;
    TEST(DuplicateHandle(GetCurrentProcess(),pi.hProcess,GetCurrentProcess(),&copy,SYNCHRONIZE,FALSE,0));
    TEST(!GetExitCodeProcess(copy,&code) && GetLastError()==ERROR_ACCESS_DENIED);
    TEST(ResumeThread(pi.hThread)==1);
    HANDLE two[2]={copy,pi.hThread};
    TEST(WaitForMultipleObjects(2,two,TRUE,4000)==WAIT_OBJECT_0);
    TEST(GetExitCodeProcess(pi.hProcess,&code));
    if (code != 0x7e11) return 0x10000 | (code & 0xffff);
    TEST(GetExitCodeThread(pi.hThread,&code) && code==0x7e11);
    TEST(CloseHandle(copy) && CloseHandle(pi.hThread) && CloseHandle(pi.hProcess));
    TEST(!GetExitCodeProcess(pi.hProcess,&code) && GetLastError()==ERROR_INVALID_HANDLE);
    char other[]="\"Child app.exe\" -inherited";
    SECURITY_ATTRIBUTES sa={sizeof(sa),0,TRUE};
    HANDLE ready=CreateEventW(&sa,FALSE,FALSE,NULL);
    HANDLE permit=CreateSemaphoreA(NULL,0,1,NULL);
    TEST(ready && permit && SetHandleInformation(permit,HANDLE_FLAG_INHERIT,HANDLE_FLAG_INHERIT));
    TEST(pass("READY",ready) && pass("PERMIT",permit));
    TEST(CreateProcessA(0,other,0,0,TRUE,0,0,"C:\\Content",&a,&pi));
    TEST(CloseHandle(pi.hThread));
    TEST(WaitForSingleObject(ready,3000)==WAIT_OBJECT_0);
    TEST(WaitForSingleObject(ready,0)==WAIT_TIMEOUT);
    TEST(ReleaseSemaphore(permit,1,0));
    TEST(WaitForSingleObject(pi.hProcess,4000)==WAIT_OBJECT_0);
    TEST(WaitForSingleObject(permit,0)==WAIT_TIMEOUT);
    TEST(CloseHandle(ready) && CloseHandle(permit));
    TEST(GetExitCodeProcess(pi.hProcess,&code) && code==0xb17d);
    char buf[16];
    TEST(GetEnvironmentVariableA("MARKER",buf,sizeof(buf)) && same(buf,"parent"));
    TEST(CloseHandle(pi.hProcess));
    TEST(CreateProcessA("Child app.exe",other,0,0,0,CREATE_SUSPENDED,0,0,&a,&pi));
    TEST(TerminateProcess(pi.hProcess,71));
    TEST(WaitForSingleObject(pi.hThread,4000)==WAIT_OBJECT_0);
    TEST(GetExitCodeProcess(pi.hProcess,&code) && code==71);
    TEST(CloseHandle(pi.hThread) && CloseHandle(pi.hProcess));
    TEST(!CreateProcessA("missing.exe",0,0,0,0,0,0,0,&a,&pi) && GetLastError()==ERROR_FILE_NOT_FOUND);
    // A program of the other kind does not start, and this one goes on as before.
    TEST(!CreateProcessA("Narrow.exe",0,0,0,0,0,0,0,&a,&pi) && GetLastError()==ERROR_BAD_EXE_FORMAT);
    TEST(!CreateProcessA("C:\\ProgramData\\other.exe",0,0,0,0,0,0,0,&a,&pi) && GetLastError()==ERROR_ACCESS_DENIED);
    TEST(!CreateProcessA("..\\..\\other.exe",0,0,0,0,0,0,0,&a,&pi) && GetLastError()==ERROR_ACCESS_DENIED);
    TEST(!CreateProcessA("Child app.exe",0,0,0,0,0,0,"missingDir",&a,&pi) && GetLastError()==ERROR_DIRECTORY);
    HANDLE local=CreateEventW(&sa,FALSE,FALSE,NULL);
    TEST(local && pass("LOCAL_EVENT",local));
    SHELLEXECUTEINFOW extended={
        .cbSize=sizeof(extended), .fMask=SEE_MASK_NOCLOSEPROCESS|SEE_MASK_FLAG_NO_UI,
        .lpVerb=L"OpEn", .lpFile=L"..\\Ship\\Child app.exe",
        .lpParameters=L"--keep \"two words\" & raw \u03bb", .lpDirectory=L"..\\Content", .nShow=SW_HIDE
    };
    TEST(ShellExecuteExW(&extended) && (uintptr_t)extended.hInstApp>32 && extended.hProcess);
    TEST(GetProcessId(extended.hProcess) && GetProcessId(extended.hProcess)!=GetCurrentProcessId());
    TEST(WaitForSingleObject(extended.hProcess,4000)==WAIT_OBJECT_0);
    TEST(GetExitCodeProcess(extended.hProcess,&code) && code==0x51eb);
    TEST(CloseHandle(extended.hProcess));
    TEST(!GetExitCodeProcess(extended.hProcess,&code) && GetLastError()==ERROR_INVALID_HANDLE);
    TEST(GetEnvironmentVariableA("MARKER",buf,sizeof(buf)) && same(buf,"parent"));
    TEST(GetCurrentDirectoryA(sizeof(buf),buf) && same(buf,"C:\\Ship"));
    SHELLEXECUTEINFOA open={
        .cbSize=sizeof(open), .fMask=SEE_MASK_NOCLOSEPROCESS|SEE_MASK_NOASYNC,
        .lpFile="\"C:\\Ship\\Child app.exe\"", .lpParameters="--keep \"two words\" & raw",
        .lpDirectory="C:\\Content"
    };
    TEST(ShellExecuteExA(&open) && (uintptr_t)open.hInstApp>32 && open.hProcess);
    TEST(WaitForSingleObject(open.hProcess,4000)==WAIT_OBJECT_0);
    TEST(GetExitCodeProcess(open.hProcess,&code) && code==0x51ea);
    TEST(CloseHandle(open.hProcess));
    open.fMask=SEE_MASK_FLAG_NO_UI;
    open.hProcess=NULL;
    TEST(ShellExecuteExA(&open) && (uintptr_t)open.hInstApp>32 && !open.hProcess);
    TEST((uintptr_t)ShellExecuteA(NULL,"open","Child app.exe","--keep \"two words\" & raw","..\\Content",SW_HIDE)==SE_ERR_FNF);
    TEST(GetLastError()==ERROR_FILE_NOT_FOUND);
    TEST((uintptr_t)ShellExecuteW(NULL,NULL,L"C:\\Ship\\Child app.exe",extended.lpParameters,L"C:\\Content",SW_HIDE)>32);
    TEST((uintptr_t)ShellExecuteA(NULL,"open","..\\Ship\\Child app.exe",open.lpParameters,"..\\Content",SW_HIDE)>32);
    extended.lpFile=L"absent.exe";
    TEST(!ShellExecuteExW(&extended) && GetLastError()==ERROR_FILE_NOT_FOUND);
    TEST((uintptr_t)extended.hInstApp==SE_ERR_FNF && !extended.hProcess);
    extended.lpFile=L"C:\\Ship\\Child app.exe";
    extended.lpDirectory=L"missingDir";
    TEST(!ShellExecuteExW(&extended) && GetLastError()==ERROR_DIRECTORY);
    TEST((uintptr_t)extended.hInstApp==SE_ERR_PNF && !extended.hProcess);
    open.cbSize--;
    TEST(!ShellExecuteExA(&open) && GetLastError()==ERROR_INVALID_PARAMETER);
    open.cbSize++;
    open.fMask=SEE_MASK_IDLIST;
    TEST(!ShellExecuteExA(&open) && GetLastError()==ERROR_NOT_SUPPORTED);
    TEST((uintptr_t)ShellExecuteA(NULL,"runas","Child app.exe",NULL,NULL,SW_HIDE)==SE_ERR_NOASSOC);
    TEST((uintptr_t)ShellExecuteW(NULL,NULL,L"notes.txt",NULL,NULL,SW_HIDE)==SE_ERR_NOASSOC);
    TEST((uintptr_t)ShellExecuteA(NULL,NULL,"Child app.exe --keep",NULL,NULL,SW_HIDE)==SE_ERR_NOASSOC);
    TEST((uintptr_t)ShellExecuteA(NULL,NULL,"C:\\ProgramData\\other.exe",NULL,NULL,SW_HIDE)==SE_ERR_ACCESSDENIED);
    TEST((uintptr_t)ShellExecuteA(NULL,NULL,"..\\..\\Ship\\Child app.exe",NULL,NULL,SW_HIDE)==SE_ERR_ACCESSDENIED);
    TEST(CloseHandle(local));
    return 0x50454348;
}
