#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0602
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <iphlpapi.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    WSADATA wsa;
    CHECK(socket(AF_INET, SOCK_STREAM, 0) == INVALID_SOCKET && WSAGetLastError() == WSANOTINITIALISED);
    CHECK(WSAStartup(0x202, &wsa) == 0 && wsa.wVersion == 0x202);
    HMODULE ws = GetModuleHandleW(L"ws2_32.dll");
    CHECK(ws && GetProcAddress(ws, MAKEINTRESOURCEA(151)) && GetProcAddress(ws, "WSAPoll"));
    union { FARPROC proc; SOCKET (WSAAPI *open)(int,int,int); } create;
    create.proc = GetProcAddress(ws, MAKEINTRESOURCEA(23));
    CHECK(create.proc);
    SOCKET s = create.open(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    CHECK(s != INVALID_SOCKET);
    DWORD type = 0;
    int size = sizeof(type);
    CHECK(!getsockopt(s, SOL_SOCKET, SO_TYPE, (char *)&type, &size) && type == SOCK_STREAM);
    u_long nonblock = 1;
    CHECK(!ioctlsocket(s, FIONBIO, &nonblock));
    struct sockaddr_in addr = {0};
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = inet_addr("127.0.0.1");
    addr.sin_port = htons(54321);
    CHECK(ntohl(addr.sin_addr.s_addr) == INADDR_LOOPBACK);
    WSAEVENT event = WSACreateEvent();
    CHECK(event && !WSAEventSelect(s, event, FD_CONNECT));
    CHECK(connect(s, (struct sockaddr *)&addr, sizeof(addr)) == SOCKET_ERROR && WSAGetLastError() == WSAENETUNREACH);
    CHECK(WSAWaitForMultipleEvents(1,&event,FALSE,0,FALSE) == WSA_WAIT_EVENT_0);
    WSANETWORKEVENTS events;
    CHECK(!WSAEnumNetworkEvents(s, event, &events) && events.lNetworkEvents == FD_CONNECT);
    CHECK(events.iErrorCode[FD_CONNECT_BIT] == WSAENETUNREACH);
    CHECK(WSAWaitForMultipleEvents(1,&event,FALSE,0,FALSE) == WSA_WAIT_TIMEOUT);
    CHECK(WSAResetEvent(event) && WSACloseEvent(event));
    fd_set fds;
    FD_ZERO(&fds);
    FD_SET(s,&fds);
    CHECK(FD_ISSET(s,&fds));
    CHECK(select(0,&fds,NULL,NULL,NULL) == 0 && !fds.fd_count);
    WSAPOLLFD fd = {s, POLLOUT, 1};
    CHECK(!WSAPoll(&fd,1,-1) && !fd.revents);
    CHECK(!closesocket(s) && closesocket(s)==SOCKET_ERROR && WSAGetLastError()==WSAENOTSOCK);
    ADDRINFOA *result = NULL;
    CHECK(!getaddrinfo("127.0.0.1","443",NULL,&result));
    CHECK(result && result->ai_family==AF_INET && ((struct sockaddr_in *)result->ai_addr)->sin_port==htons(443));
    freeaddrinfo(result);
    ADDRINFOEXW *ex = NULL;
    CHECK(!GetAddrInfoExW(L"::1",L"80",NS_ALL,NULL,NULL,&ex,NULL,NULL,NULL,NULL));
    CHECK(ex && ex->ai_family==AF_INET6 && ex->ai_addrlen==28 && !ex->ai_next);
    FreeAddrInfoExW(ex);
    CHECK(getaddrinfo("host.invalid",NULL,NULL,&result)==WSAHOST_NOT_FOUND && !result);
    CHECK(!WSACleanup());
    FIXED_INFO info;
    ULONG len=0;
    CHECK(GetNetworkParams(NULL,&len)==ERROR_BUFFER_OVERFLOW && len==sizeof(info));
    CHECK(!GetNetworkParams(&info,&len) && info.HostName[0]=='B');
    WCHAR name[32];
    CHECK(IdnToAscii(0,L"b\x00fc" L"cher.de",-1,name,32)==17 && name[0]=='x' && name[12]=='a' && name[16]==0);
    HMODULE icmp=LoadLibraryA("icmp.dll");
    union { FARPROC proc; HANDLE (WINAPI *create)(void); BOOL (WINAPI *close)(HANDLE); } f;
    CHECK(icmp && GetProcAddress(icmp,"IcmpSendEcho"));
    f.proc=GetProcAddress(icmp,"IcmpCreateFile");
    CHECK(f.proc);
    HANDLE echo=f.create();
    CHECK(echo!=INVALID_HANDLE_VALUE);
    f.proc=GetProcAddress(icmp,"IcmpCloseHandle");
    CHECK(f.proc && f.close(echo) && !f.close(echo) && GetLastError()==ERROR_INVALID_HANDLE);
    return 0x57534132;
}
