#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wininet.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    HINTERNET s=InternetOpenA("probe",INTERNET_OPEN_TYPE_DIRECT,NULL,NULL,0);
    CHECK(s);
    HINTERNET c=InternetConnectW(s,L"test.invalid",80,NULL,NULL,INTERNET_SERVICE_HTTP,0,0);
    CHECK(c && s!=c);
    HINTERNET r=HttpOpenRequestA(c,"GET","/",NULL,NULL,NULL,0,0);
    CHECK(r && c!=r);
    DWORD value=0, bytes=sizeof(value);
    CHECK(InternetQueryOptionA(r,INTERNET_OPTION_HANDLE_TYPE,&value,&bytes) && value==INTERNET_HANDLE_TYPE_HTTP_REQUEST);
    CHECK(!HttpSendRequestA(r,NULL,0,NULL,0) && GetLastError()==ERROR_INTERNET_CANNOT_CONNECT);
    char buf[2]={1,2};
    CHECK(!InternetReadFile(r,buf,2,&bytes) && !bytes && buf[0]==1 && GetLastError()==ERROR_INTERNET_INCORRECT_HANDLE_STATE);
    CHECK(InternetCloseHandle(s));
    CHECK(!InternetCloseHandle(r) && GetLastError()==ERROR_INVALID_HANDLE);
    return 0x494e4554;
}
