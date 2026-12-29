#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
uint64_t entry(void) {
    CREATEFILE2_EXTENDED_PARAMETERS opt={.dwSize=sizeof(opt)};
    HANDLE file=CreateFile2(L"a.tmp",GENERIC_WRITE|GENERIC_READ,0,CREATE_NEW,&opt);
    DWORD n=0;
    CHECK(file!=INVALID_HANDLE_VALUE && WriteFile(file,"abc",3,&n,NULL) && n==3);
    FILE_END_OF_FILE_INFO end={.EndOfFile.QuadPart=2};
    CHECK(SetFileInformationByHandle(file,FileEndOfFileInfo,&end,sizeof(end)));
    CHECK(GetFileSize(file,NULL)==2 && SetFilePointer(file,0,NULL,FILE_CURRENT)==3 && CloseHandle(file));
    CHECK(CopyFile2(L"a.tmp",L"b.tmp",NULL)==S_OK);
    CHECK(!CopyFileExW(L"a.tmp",L"b.tmp",NULL,NULL,NULL,COPY_FILE_FAIL_IF_EXISTS) && GetLastError()==ERROR_FILE_EXISTS);
    BOOL cancel=TRUE;
    CHECK(!CopyFileExW(L"a.tmp",L"c.tmp",NULL,NULL,&cancel,0) && GetLastError()==ERROR_REQUEST_ABORTED);
    file=CreateFile2(L"b.tmp",GENERIC_READ|DELETE,0,OPEN_EXISTING,NULL);
    char data[3]={0};
    CHECK(file!=INVALID_HANDLE_VALUE && ReadFile(file,data,3,&n,NULL) && n==2 && data[1]=='b');
    FILE_DISPOSITION_INFO del={.DeleteFile=TRUE};
    CHECK(SetFileInformationByHandle(file,FileDispositionInfo,&del,sizeof(del)) && CloseHandle(file));
    CHECK(GetFileAttributesW(L"b.tmp")==INVALID_FILE_ATTRIBUTES);
    return 0x46455854;
}
