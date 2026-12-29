#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
typedef struct { uint64_t metadata[5]; uint32_t code,flags; } Error;
__declspec(dllimport) HMODULE Baselib_DynamicLibrary_OpenUtf16(const WCHAR*, Error*);
__declspec(dllimport) void *Baselib_DynamicLibrary_GetFunction(HMODULE,const char*,Error*);
__declspec(dllimport) void Baselib_DynamicLibrary_Close(HMODULE);
__declspec(dllimport) unsigned Baselib_ErrorState_Explain(Error*,char*,unsigned,int);
uint64_t entry(void) {
    Error err={0};
    HMODULE dll=Baselib_DynamicLibrary_OpenUtf16(L"kernel32.dll",&err);
    if (!dll || err.code) return 1;
    DWORD (WINAPI *id)(void)=Baselib_DynamicLibrary_GetFunction(dll,"GetCurrentThreadId",&err);
    if (!id || id()!=GetCurrentThreadId() || err.code) return 2;
    if (Baselib_DynamicLibrary_GetFunction(dll,"UnknownTestSymbol",&err) || err.code!=0x06000001) return 3;
    char msg[8];
    if (Baselib_ErrorState_Explain(&err,msg,8,0)<=8 || msg[7]!=0) return 4;
    if (Baselib_DynamicLibrary_GetFunction(dll,"GetCurrentThreadId",&err)) return 5;
    Baselib_DynamicLibrary_Close(dll);
    return 0x424c4452;
}
