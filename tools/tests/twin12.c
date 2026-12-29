#include <stdio.h>
#include <stdlib.h>
#include <assert.h>
#include <stdint.h>
#include <string.h>
static unsigned calls;
static FILE *maps(const char *path,const char *mode) {
    assert(!strcmp(path,"/proc/self/maps") && !strcmp(mode,"re"));
    FILE *f=tmpfile();
    assert(f);
    ++calls;
    for (unsigned i=1;i<=16;++i)
        fprintf(f,"%x-%x rw-s 0 00:01 2 /dev/kgsl-3d0\n",4096*i,4096*(i+1));
    fputs("12000-14000 rw-s 0000 00:01 2 /not/kgsl\n",f);
    fputs("14000-15000 rw-s 0000 00:01 2 /dev/kgslfoo\n",f);
    fputs("15000-16000 rw-s 0000 00:01 2 /prefix/dev/kgsl-3d0\n",f);
    for(int i=0;i<1023;++i) fputc('a',f);
    fputs("16000-17000 rw-s 0000 00:01 2 /dev/kgsl-3d0\n",f);
    fputs("17000-18000 rw-s 0000 00:01 2 /dev/kgsl-3d0",f);
    rewind(f);
    return f;
}
#define fopen maps
#include "../../native/twin12.h"
#undef fopen
static TwinCheck12 entry(unsigned i, size_t size) {
    return (TwinCheck12){.candidate=(void*)((uintptr_t)i*4096),.size=size};
}
int main(void) {
    TwinCheck12 j[24]={0};
    for(unsigned i=1;i<24;i++) {
        j[i]=entry(i, i==18||i==2?8192:4096);
        j[i].next=&j[i-1];
    }
    j[0]=entry(3,4096);
    scan_twins12(&j[23]);
    for(unsigned i=0;i<24;i++)assert(j[i].found==(i>=1&&i<=16&&i!=2&&i!=3));
    TwinCheck12 single=entry(1,4096);
    submit_twin12(NULL,&single);
    assert(confirmed_twin12(NULL,&single)==single.candidate);
    for(unsigned round=0;round<32;round++) {
        TwinChecks12 *q=start_twins12();assert(q);
        for(unsigned r=0;r<16;r++) {
            for(unsigned i=1;i<17;i++) {
                j[i]=entry(i,4096);
                submit_twin12(q,&j[i]);
            }
            for(unsigned i=1;i<17;i++)
                assert(confirmed_twin12(q,&j[i])==j[i].candidate);
        }
        TwinCheck12 extra=entry(6,4096);
        submit_twin12(q,&extra);
        stop_twins12(q);
        assert(extra.done && extra.found);
    }
    printf("PASS coverage, duplicates, incomplete lines, drain and fallback. 8192 queued checks, %u scans including extra and synchronous cases\n", calls);
}
