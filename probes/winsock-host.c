#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0602
#include <winsock2.h>
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    WSADATA data;
    CHECK(!WSAStartup(0x202,&data));
    SOCKET listener = socket(AF_INET,SOCK_STREAM,0);
    SOCKET client = socket(AF_INET,SOCK_STREAM,0);
    CHECK(client!=INVALID_SOCKET && listener!=INVALID_SOCKET);
    struct sockaddr_in addr = {0};
    int len=sizeof(addr);
    addr.sin_family=AF_INET;
    addr.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
    CHECK(!bind(listener,(struct sockaddr *)&addr,len));
    CHECK(!getsockname(listener,(struct sockaddr *)&addr,&len) && addr.sin_port!=0);
    CHECK(!listen(listener,1));
    CHECK(!connect(client,(struct sockaddr *)&addr,len) || WSAGetLastError()==WSAEWOULDBLOCK);
    SOCKET peer=INVALID_SOCKET;
    for (unsigned i=0;i<4096 && peer==INVALID_SOCKET;i++) peer=accept(listener,NULL,NULL);
    CHECK(peer!=INVALID_SOCKET);
    CHECK(send(client,"ping",4,0)==4);
    WSAPOLLFD fd={peer,POLLRDNORM,0};
    for (unsigned i=0;i<4096 && !fd.revents;i++) CHECK(WSAPoll(&fd,1,0)>=0);
    CHECK(fd.revents & POLLRDNORM);
    char buf[4];
    CHECK(recv(peer,buf,4,0)==4 && buf[0]=='p' && buf[1]=='i' && buf[2]=='n' && buf[3]=='g');
    CHECK(!closesocket(client) && !closesocket(peer) && !closesocket(listener) && !WSACleanup());
    return 0x57534148;
}
