#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define PAGE 4096
#define MIB (1ull << 20)
#define TIB (1ull << 40)
#define RESERVE (MEM_COMMIT|MEM_RESERVE)
#define RW PAGE_READWRITE
#define RX PAGE_EXECUTE_READ
#define RWX PAGE_EXECUTE_READWRITE
#ifndef ITERATIONS
#define ITERATIONS 1024
#endif

static void write_constant(volatile BYTE *p,BYTE n) {
    p[0]=0xb8;p[1]=n;p[2]=p[3]=p[4]=0;p[5]=0xc3;
}

uint64_t entry(void) {
    BYTE *p=VirtualAlloc(NULL,64*MIB,MEM_RESERVE,RW);
    if(!p || ((uintptr_t)p&65535))return 1;
    if(VirtualAlloc(p+1,5*PAGE-1,MEM_COMMIT,RW)!=p)return 2;
    p[0]=5;p[2*PAGE]=9;p[4*PAGE]=17;
    if(VirtualAlloc(p+PAGE,7*PAGE,MEM_COMMIT,RW)!=p+PAGE)return 3;
    if(p[0]!=5||p[2*PAGE]!=9||p[4*PAGE]!=17||p[7*PAGE])return 4;
    if(!VirtualFree(p+PAGE+1,2*PAGE,MEM_DECOMMIT))return 5;
    MEMORY_BASIC_INFORMATION status;
    if(!VirtualQuery(p+PAGE,&status,sizeof(status)) || status.RegionSize!=3*PAGE ||
       status.State!=MEM_RESERVE || status.AllocationBase!=p || status.AllocationProtect!=RW)return 6;
    DWORD old;
    if(VirtualProtect(p,5*PAGE,RW,&old))return 7;
    if(VirtualAlloc(p+PAGE,4*PAGE,MEM_COMMIT,RW)!=p+PAGE)return 8;
    if(p[0]!=5||p[2*PAGE]!=0||p[4*PAGE]!=17)return 9;
    if(!VirtualProtect(p+2*PAGE,PAGE,PAGE_READONLY,&old) || old!=RW)return 10;
    if(!VirtualProtect(p,8*PAGE,RW,&old)||old!=RW)return 11;
    if(!VirtualQuery(p,&status,sizeof(status))||status.RegionSize!=8*PAGE)return 12;
    BYTE *exec=p+2*PAGE;
    write_constant(exec,5);
    if(!VirtualProtect(exec,PAGE,RX,&old))return 13;
    int (*f)(void)=(int (*)(void))exec;
    if(f()!=5)return 14;
    if(!VirtualFree(exec,PAGE,MEM_DECOMMIT))return 15;
    if(VirtualAlloc(exec,PAGE,MEM_COMMIT,RWX)!=exec||*exec)return 16;
    write_constant(exec,23);
    if(f()!=23)return 17;
    write_constant(exec,42);
    if(f()!=42)return 18;
    if(!VirtualFree(p,0,MEM_DECOMMIT)||!VirtualFree(p,0,MEM_RELEASE))return 19;
    if(VirtualAlloc(NULL,TIB,MEM_RESERVE,RW) || GetLastError()!=ERROR_NOT_ENOUGH_MEMORY)return 26;
    p=VirtualAlloc(NULL,64*1024*MIB,MEM_RESERVE,RW);
    if(!p)return 20;
    BYTE *last=p+64*1024*MIB-PAGE;
    if(VirtualAlloc(last,PAGE,MEM_COMMIT,RW)!=last || VirtualAlloc(p,PAGE,MEM_COMMIT,RW)!=p)return 21;
    p[0]=16;last[0]=26;
    if(last[0]+p[0]!=42 || !VirtualFree(p,0,MEM_RELEASE))return 22;
    for(unsigned i=0;i<ITERATIONS;i++) {
        volatile BYTE *v=VirtualAlloc(NULL,16*MIB,RESERVE,RW);
        if(!v || v[0]!=0 || v[16*MIB-1]!=0)return 23;
        v[0]=42;v[16*MIB-1]=23;
        if(!VirtualFree((void*)v,0,MEM_RELEASE))return 24;
    }
    MEMORYSTATUSEX mem;
    mem.dwLength=sizeof(mem);
    if(!GlobalMemoryStatusEx(&mem)||mem.ullAvailPhys>mem.ullTotalPhys||
        mem.ullTotalPhys>12*1024*MIB||mem.dwMemoryLoad>100)return 25;
    return 42;
}
