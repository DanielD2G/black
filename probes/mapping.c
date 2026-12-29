#include <stdint.h>
#include <windows.h>
#include <string.h>

#define STRIDE (256u << 10)
#define RUNS 32
#define LENGTH (STRIDE * RUNS + 5)
static BYTE copy[2*STRIDE];

static BOOL check_mapped(const volatile BYTE *p) {
    for (unsigned i=0; i<RUNS; i++) {
        if (p[i*STRIDE]!=i+1 || p[(i+1)*STRIDE-1]!=i+1) return FALSE;
    }
#ifdef SCAN
    for(unsigned i=0;i<RUNS*STRIDE;i+=4096) {
        if (p[i]!=i/STRIDE+1) return FALSE;
    }
#endif
    return p[LENGTH-1]==42 && p[LENGTH]==0;
}

uint64_t entry(void) {
    WIN32_FIND_DATAW info;
    HANDLE dir=FindFirstFileW(L"C:\\Users\\Player\\Documents",&info);
    if(dir==INVALID_HANDLE_VALUE || !(info.dwFileAttributes&FILE_ATTRIBUTE_DIRECTORY))return 1;
    if(!FindClose(dir))return 2;
    dir=FindFirstFileExW(L"..\\content\\*.BIN",FindExInfoBasic,&info,
                         FindExSearchNameMatch,NULL,FIND_FIRST_EX_LARGE_FETCH);
    if(dir==INVALID_HANDLE_VALUE || info.nFileSizeLow!=LENGTH)return 3;
    if(FindNextFileW(dir,&info) || GetLastError()!=ERROR_NO_MORE_FILES || !FindClose(dir))return 4;
    HANDLE f=CreateFileW(L"..\\content\\data.bin",GENERIC_READ,FILE_SHARE_READ,NULL,
                         OPEN_EXISTING,0,NULL);
    if(f==INVALID_HANDLE_VALUE)return 5;
    HANDLE map=CreateFileMappingA(f,NULL,PAGE_READONLY,0,0,"test-map");
    if(!map || !CloseHandle(f))return 6;
    HANDLE alias=OpenFileMappingW(FILE_MAP_READ,FALSE,L"test-map");
    if(!alias || !CloseHandle(map))return 7;
    if(MapViewOfFile(alias,FILE_MAP_WRITE,0,0,0))return 8;
    if(MapViewOfFile(alias,FILE_MAP_READ,0,1,0) || GetLastError()!=ERROR_MAPPED_ALIGNMENT)return 9;
    const BYTE *p=MapViewOfFile(alias,FILE_MAP_READ,0,0,0);
    if(!p)return 10;
    const BYTE *q=MapViewOfFileEx(alias,FILE_MAP_READ,0,3*STRIDE,STRIDE,NULL);
    if(!q || !CloseHandle(alias))return 11;
    MEMORY_BASIC_INFORMATION mem;
    if(!VirtualQuery(p+STRIDE,&mem,sizeof(mem)) || mem.AllocationBase!=p ||
       mem.Protect!=PAGE_READONLY || mem.Type!=MEM_MAPPED || mem.State!=MEM_COMMIT)return 12;
    DWORD old;
    if(VirtualProtect((void*)p,4096,PAGE_READWRITE,&old))return 13;
    if(VirtualFree((void*)p,0,MEM_RELEASE))return 14;
    if(!check_mapped(p) || q[0]!=4 || q[STRIDE-1]!=4 || !check_mapped(p))return 15;
    uint64_t cross=*(const volatile uint64_t*)(p+STRIDE-4);
    if(cross!=UINT64_C(0x0202020201010101))return 16;
    memcpy(copy,p+STRIDE/2,sizeof(copy));
    if(copy[0]!=1 || copy[STRIDE]!=2 || copy[sizeof(copy)-1]!=3)return 17;
    const BYTE *from=p+11*STRIDE;
    BYTE *to=copy;
    size_t count=sizeof(copy);
    __asm__ volatile("rep movsb" : "+D"(to), "+S"(from), "+c"(count) :: "memory");
    if(copy[0]!=12 || copy[STRIDE]!=13 || copy[sizeof(copy)-1]!=13)return 18;
    if(memcmp(p+11*STRIDE,copy,sizeof(copy))!=0 || memcmp(copy,q,STRIDE)==0)return 22;
    if(!FlushViewOfFile(p,LENGTH) || !UnmapViewOfFile(p) || UnmapViewOfFile(p))return 19;
    if(q[3]!=4 || !UnmapViewOfFile(q))return 20;
    if(OpenFileMappingA(FILE_MAP_READ,FALSE,"test-map"))return 21;
    return 42;
}
