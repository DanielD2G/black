#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
#include <mmreg.h>
#include <msacm.h>
#include <stdint.h>
#define CHECK(x) do {if (!(x)) return __LINE__;} while (0)
_Static_assert(sizeof(ACMSTREAMHEADER)==124,"ACMSTREAMHEADER Win64");
static BYTE in[4] = {0,64,128,255};
static short pcm[4];
static BYTE compressed[8] = {0,16,0,2,0,1,0,0x11};
static const struct __attribute__((packed)) {
    WAVEFORMATEX fmt;
    WORD frames, count;
    short coef[2];
} adpcm = {{2,1,8000,16000,8,4,8},4,1,{256,0}};

uint64_t entry(void) {
    WAVEFORMATEX src={1,1,8000,8000,1,8,0},dst={.wFormatTag=1};
    HACMSTREAM stream=NULL;
    DWORD n=0;
    CHECK(acmStreamSize(NULL,4,&n,0)==MMSYSERR_INVALHANDLE);
    CHECK(!acmFormatSuggest(NULL,&src,&dst,sizeof(dst),ACM_FORMATSUGGESTF_WFORMATTAG));
    CHECK(dst.wFormatTag==1 && dst.wBitsPerSample==16 && dst.nBlockAlign==2 && dst.nAvgBytesPerSec==16000);
    CHECK(!acmStreamOpen(NULL,NULL,&src,&dst,NULL,0,0,ACM_STREAMOPENF_QUERY));
    CHECK(!acmStreamOpen(&stream,NULL,&src,&dst,NULL,0,0,ACM_STREAMOPENF_NONREALTIME) && stream);
    CHECK(!acmStreamSize(stream,sizeof(in),&n,ACM_STREAMSIZEF_SOURCE) && n==sizeof(pcm));
    CHECK(acmStreamSize(stream,sizeof(in),&n,2)==MMSYSERR_INVALFLAG);
    ACMSTREAMHEADER h={.cbStruct=sizeof(h),.pbSrc=in,.cbSrcLength=sizeof(in),.pbDst=(BYTE *)pcm,.cbDstLength=sizeof(pcm)};
    CHECK(acmStreamConvert(stream,&h,0)==ACMERR_UNPREPARED);
    CHECK(!acmStreamPrepareHeader(stream,&h,0) && (h.fdwStatus & ACMSTREAMHEADER_STATUSF_PREPARED));
    h.cbSrcLength++;
    CHECK(acmStreamConvert(stream,&h,0)==MMSYSERR_INVALPARAM);
    h.cbSrcLength--;
    CHECK(!acmStreamConvert(stream,&h,0) && h.cbSrcLengthUsed==4 && h.cbDstLengthUsed==8);
    CHECK(pcm[0]==-32768 && pcm[1]==-16384 && !pcm[2] && pcm[3]==32512);
    CHECK(!acmStreamUnprepareHeader(stream,&h,0) && !(h.fdwStatus&ACMSTREAMHEADER_STATUSF_PREPARED));
    CHECK(!acmStreamClose(stream,0) && acmStreamClose(stream,0)==MMSYSERR_INVALHANDLE);
    CHECK(!acmStreamOpen(&stream,NULL,(WAVEFORMATEX *)&adpcm,&dst,NULL,0,0,0));
    h.pbSrc=compressed; h.cbSrcLength=sizeof(compressed);
    CHECK(!acmStreamPrepareHeader(stream,&h,0) && !acmStreamConvert(stream,&h,ACM_STREAMCONVERTF_BLOCKALIGN));
    CHECK(h.cbDstLengthUsed==8 && pcm[0]==1 && pcm[1]==2 && pcm[2]==18 && pcm[3]==34);
    CHECK(!acmStreamUnprepareHeader(stream,&h,0) && !acmStreamClose(stream,0));
    return 0x41434d31;
}
