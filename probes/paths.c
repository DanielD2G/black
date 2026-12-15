#include <stdint.h>
#include <windows.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <commdlg.h>

static BYTE data[4096];
static WCHAR buffer[512];
static BOOL eq(const WCHAR *a,const WCHAR *b) {
    while (*a && *a==*b) { ++a; ++b; }
    return *a==*b;
}

static BOOL check_version(const WCHAR *path){
    DWORD n=GetFileVersionInfoSizeW(path,NULL);
    if(!n || n>sizeof(data) || !GetFileVersionInfoW(path,0,n,data)) return FALSE;
    VS_FIXEDFILEINFO *v;
    UINT len;
    if(!VerQueryValueW(data,L"\\",(void **)&v,&len) || len<sizeof(*v))return FALSE;
    VS_FIXEDFILEINFO *a;
    if(!VerQueryValueA(data,"\\",(void **)&a,&len) || a!=v || len!=sizeof(*v))return FALSE;
    WORD *table;
    if(!VerQueryValueA(data,"\\VarFileInfo\\Translation",(void **)&table,&len) ||
       len!=4 || table[0]!=0x409 || table[1]!=1200)return FALSE;
    char *name,*description;
    if(!VerQueryValueA(data,"\\StringFileInfo\\040904b0\\ProductName",(void **)&name,&len) ||
       len!=6 || (BYTE *)name<data || (BYTE *)name+len>data+n ||
       !VerQueryValueA(data,"\\StringFileInfo\\040904B0\\FileDescription",(void **)&description,&len) ||
       len!=6 || description[0]!='P' || description[5] || name[0]!='B' || name[4]!='k' || name[5])return FALSE;
    WCHAR *wide;
    if(!VerQueryValueW(data,L"\\StringFileInfo\\040904B0\\ProductName",(void **)&wide,&len) ||
       len!=6 || !eq(wide,L"Black"))return FALSE;
    if(VerQueryValueA(data,"\\missing",(void **)&name,&len) || len)return FALSE;
    return v->dwFileVersionMS==0x00010002 && v->dwFileVersionLS==0x00030004;
}

uint64_t entry(void) {
    const WCHAR *exe=L"C:\\Ship\\Sample Game.exe";
    if(!GetModuleFileNameW(NULL,buffer,512) || !eq(exe,buffer))return 1;
    if(!GetModuleHandleW(L"Sample Game.exe") || GetModuleHandleW(exe)!=GetModuleHandleW(NULL))return 2;
    if(!GetCurrentDirectoryW(512,buffer) || !eq(buffer,L"C:\\Ship"))return 3;
    WCHAR *command=GetCommandLineW();
    int argc=0;
    WCHAR **argv=CommandLineToArgvW(command,&argc);
    if(!argv || argc!=3 || !eq(argv[0],exe) || !eq(argv[1],L"-test") || !eq(argv[2],L"two words"))return 4;
    if(LocalFree(argv))return 5;
    if(!check_version(exe))return 6;
    if(!check_version(L"Check.dll"))return 7;
    HMODULE lib=LoadLibraryW(L"Check.dll");
    if(!lib || !GetModuleFileNameW(lib,buffer,512) || !eq(buffer,L"C:\\Ship\\Check.dll"))return 8;
    if(!check_version(buffer))return 9;
    if(!SetCurrentDirectoryW(L"..\\Content"))return 10;
    if(!GetCurrentDirectoryW(512,buffer) || !eq(buffer,L"C:\\Content"))return 11;
    if(GetFileAttributesA("data.bin")==INVALID_FILE_ATTRIBUTES)return 12;
    WCHAR *file;
    if(!GetFullPathNameW(L"../Ship/Check.dll",512,buffer,&file) || !eq(file,L"Check.dll"))return 13;
    if(!FreeLibrary(lib))return 14;
    lib=LoadLibraryW(L"Check.dll");
    if(!lib || !GetModuleFileNameW(lib,buffer,512) || !eq(buffer,L"C:\\Ship\\Check.dll"))return 15;
    if(!SetCurrentDirectoryW(L"..\\..\\.."))return 16;
    if(!GetCurrentDirectoryW(512,buffer) || !eq(buffer,L"C:\\"))return 17;
    if(GetFileAttributesW(L"../outside")!=INVALID_FILE_ATTRIBUTES)return 18;
    if(GetCommandLineW()!=command)return 19;
    if(PathCombineW(buffer,L"C:\\Content",L"..\\Ship")!=buffer || !eq(buffer,L"C:\\Ship"))return 20;
    if(!PathAppendW(buffer,L"Check.dll") || !PathFileExistsW(buffer))return 21;
    char *path=(char *)data;
    if(PathCombineA(path,"C:\\Ship","..\\Content")!=path)return 22;
    if(!PathAppendA(path,"data.bin") || !PathFileExistsA(path))return 23;
    if(!PathCombineA(path,"C:\\Ship","missing") || PathFileExistsA(path))return 24;
    if(GetFileTitleA(path,NULL,0)!=8 || GetFileTitleA(path,path,8) || path[0]!='m' || path[7])return 25;
    if(GetFileTitleW(exe,buffer,512) || !eq(buffer,L"Sample Game.exe"))return 26;
    return 42;
}
