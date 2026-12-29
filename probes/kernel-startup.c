#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <tlhelp32.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
uint64_t entry(void) {
    ULONG n=0, size=0;
    WCHAR w[24];
    CHECK(GetThreadPreferredUILanguages(MUI_LANGUAGE_NAME,&n,NULL,&size) && n==1 && size==7);
    size=4;
    CHECK(!GetThreadPreferredUILanguages(MUI_LANGUAGE_NAME,&n,w,&size) && GetLastError()==ERROR_INSUFFICIENT_BUFFER && size==7);
    CHECK(SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME,L"es-AR\0en-US\0",&n) && n==2);
    size=24;
    CHECK(GetThreadPreferredUILanguages(MUI_LANGUAGE_NAME,&n,w,&size) && size==13 && w[3]=='A' && w[6]=='e' && !w[12]);
    WORD flags[3]={0};
    CHECK(GetStringTypeA(0x409,CT_CTYPE1,"A1",2,flags) && (flags[0]&C1_UPPER) && (flags[1]&C1_DIGIT));
    CHECK(GetStringTypeExW(0x409,CT_CTYPE1,L"a",1,flags) && (flags[0]&C1_LOWER));
    char mapped[8];
    CHECK(LCMapStringA(0x409,LCMAP_UPPERCASE,"ab",-1,mapped,8)==3 && !lstrcmpA(mapped,"AB"));
    CHECK(!LCMapStringA(0x409,LCMAP_UPPERCASE,"ab",-1,mapped,2) && GetLastError()==122);
    CHECK(GetLogicalDrives()&4);
    DWORD adjust,inc;
    BOOL disabled;
    CHECK(GetSystemTimeAdjustment(&adjust,&inc,&disabled) && adjust==inc && inc && disabled);
    FlushProcessWriteBuffers();
    HANDLE snap=CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD,0);
    THREADENTRY32 th={.dwSize=sizeof(th)};
    CHECK(snap!=INVALID_HANDLE_VALUE && Thread32First(snap,&th) && th.th32ThreadID==GetCurrentThreadId());
    CHECK(!Thread32Next(snap,&th) && GetLastError()==ERROR_NO_MORE_FILES && CloseHandle(snap));
    snap=CreateToolhelp32Snapshot(TH32CS_SNAPMODULE,GetCurrentProcessId());
    MODULEENTRY32 mod;
    MODULEENTRY32W wide;
    mod.dwSize=sizeof(mod)-1;
    CHECK(snap!=INVALID_HANDLE_VALUE && !Module32First(snap,&mod) && GetLastError()==ERROR_BAD_LENGTH);
    mod.dwSize=sizeof(mod);
    wide.dwSize=sizeof(wide);
    CHECK(Module32First(snap,&mod) && mod.hModule==GetModuleHandleW(NULL) && mod.szModule[0] && mod.szExePath[0]);
    CHECK(Module32FirstW(snap,&wide) && wide.hModule==mod.hModule && wide.szModule[0]==mod.szModule[0] && wide.modBaseSize);
    CHECK(CloseHandle(snap) && !Module32NextW(snap,&wide) && GetLastError()==ERROR_INVALID_HANDLE);
    HANDLE proc=OpenProcess(PROCESS_VM_READ|PROCESS_QUERY_INFORMATION,FALSE,GetCurrentProcessId());
    DWORD value=12345,copy=0;
    SIZE_T bytes=0;
    CHECK(proc && GetProcessId(proc)==GetCurrentProcessId());
    CHECK(ReadProcessMemory(proc,&value,&copy,sizeof(value),&bytes) && bytes==4 && copy==value);
    CHECK(CloseHandle(proc) && !OpenProcess(PROCESS_VM_READ,FALSE,0) && GetLastError()==87);
    DWORD_PTR pm,sm;
    CHECK(GetProcessAffinityMask(GetCurrentProcess(),&pm,&sm) && pm && !SetProcessAffinityMask(GetCurrentProcess(),0) && GetLastError()==87);
    CHECK(SetProcessAffinityMask(GetCurrentProcess(),pm));
    CHECK(!WaitNamedPipeW(L"\\\\.\\pipe\\absent",0) && GetLastError()==ERROR_FILE_NOT_FOUND);
    DLL_DIRECTORY_COOKIE cookie=AddDllDirectory(L"C:\\game");
    CHECK(cookie && RemoveDllDirectory(cookie) && !RemoveDllDirectory(cookie) && GetLastError()==87);
    CHECK(!CreateHardLinkW(L"link",L"target",NULL) && GetLastError()==ERROR_NOT_SUPPORTED);
    return 0x4b535441;
}
