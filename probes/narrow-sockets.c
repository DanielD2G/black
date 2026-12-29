// Sets of sockets of a 32-bit program. Their handles have four bytes there, and
// a set can be longer or shorter than the one of the headers.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0601
#define FD_SETSIZE 100
#include <winsock2.h>
#include <windows.h>
#include <stdint.h>

// The compiler asks for it, and there is no runtime.
void *memset(void *to, int value, size_t size) {
    void *at = to;
    __asm__ volatile("rep stosb" : "+D"(at), "+c"(size) : "a"(value) : "memory");
    return to;
}

static uint32_t run(void) {
    WSADATA data;
    if (WSAStartup(MAKEWORD(2, 2), &data)) return 1;
    // More sockets than the 64 of the headers.
    static SOCKET list[FD_SETSIZE];
    for (int i = 0; i < FD_SETSIZE; ++i) {
        struct sockaddr_in address = {.sin_family = AF_INET};
        address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        list[i] = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
        if (list[i] == INVALID_SOCKET || bind(list[i], (void *)&address, sizeof address)) return 2;
    }
    struct { uint32_t before; fd_set set; uint32_t after; } wait = {0x5a5a5a5a, {0}, 0x5a5a5a5a};
    for (int i = 0; i < FD_SETSIZE; ++i) FD_SET(list[i], &wait.set);
    struct timeval now = {0, 0};
    if (select(0, 0, &wait.set, 0, &now) != FD_SETSIZE || wait.set.fd_count != FD_SETSIZE) return 3;
    if (!FD_ISSET(list[99], &wait.set) || wait.before != 0x5a5a5a5a || wait.after != 0x5a5a5a5a) return 4;
    // Only the last one has something to read.
    struct sockaddr_in to;
    int size = sizeof to;
    if (getsockname(list[99], (void *)&to, &size) || sendto(list[0], "x", 1, 0, (void *)&to, size) != 1) return 5;
    now.tv_sec = 5;
    if (select(0, &wait.set, 0, 0, &now) != 1 || wait.set.fd_count != 1 || wait.set.fd_array[0] != list[99])
        return 6;
    // A set for one socket, at the end of what the program has.
    uint8_t *page = VirtualAlloc(0, 8192, MEM_RESERVE, PAGE_READWRITE);
    if (!page || !VirtualAlloc(page, 4096, MEM_COMMIT, PAGE_READWRITE)) return 7;
    struct { u_int count; SOCKET socket; } *one = (void *)(page + 4096 - 8);
    one->count = 1;
    one->socket = list[7];
    if (select(0, 0, (void *)one, 0, &now) != 1 || one->count != 1 || one->socket != list[7]) return 8;
    for (int i = 0; i < FD_SETSIZE; ++i) closesocket(list[i]);
    WSACleanup();
    return 0x33320015;
}

uint32_t __stdcall entry(void) { ExitProcess(run()); }
