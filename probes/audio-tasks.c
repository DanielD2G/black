#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <avrt.h>
#include <mmsystem.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define PROC(m, name) ((__typeof__(&name))(uintptr_t)GetProcAddress(m,#name))
static DWORD WINAPI worker(void *arg) {
    DWORD index = 0;
    CHECK(!AvRevertMmThreadCharacteristics(arg) && GetLastError()==ERROR_INVALID_HANDLE);
    HANDLE task = AvSetMmThreadCharacteristicsW(L"Pro Audio",&index);
    CHECK(task && task!=arg && index);
    CHECK(AvSetMmThreadPriority(task,AVRT_PRIORITY_HIGH) && AvRevertMmThreadCharacteristics(task));
    return 0;
}
uint64_t entry(void) {
    HMODULE av = LoadLibraryA("avrt.dll");
    CHECK(av && PROC(av,AvSetMmThreadCharacteristicsA) && PROC(av,AvSetMmThreadCharacteristicsW));
    CHECK(PROC(av,AvRevertMmThreadCharacteristics));
    DWORD index=0, code=99;
    CHECK(!AvSetMmThreadCharacteristicsA(NULL,&index) && GetLastError()==1550);
    CHECK(!AvSetMmThreadCharacteristicsW(L"Audio",NULL) && GetLastError()==ERROR_INVALID_HANDLE);
    HANDLE task = AvSetMmThreadCharacteristicsA("Audio",&index);
    CHECK(task && index);
    CHECK(!AvSetMmThreadPriority(task,(AVRT_PRIORITY)3) && GetLastError()==ERROR_INVALID_PARAMETER);
    HANDLE t = CreateThread(NULL,0,worker,task,0,NULL);
    CHECK(t && WaitForSingleObject(t,5000)==WAIT_OBJECT_0 && GetExitCodeThread(t,&code) && !code && CloseHandle(t));
    CHECK(AvSetMmThreadPriority(task,AVRT_PRIORITY_NORMAL) && AvRevertMmThreadCharacteristics(task));
    CHECK(!AvRevertMmThreadCharacteristics(task) && GetLastError()==ERROR_INVALID_HANDLE);
    HMODULE mm = LoadLibraryA("winmm.dll");
    __typeof__(&waveOutSetVolume) set = PROC(mm,waveOutSetVolume);
    CHECK(set && set(NULL,0)==MMSYSERR_INVALHANDLE && waveOutGetVolume(NULL,NULL)==MMSYSERR_INVALPARAM);
    if (waveOutGetNumDevs()) {
        WAVEOUTCAPSW caps;
        CHECK(!waveOutGetDevCapsW(0,&caps,sizeof(caps)) && (caps.dwSupport & WAVECAPS_VOLUME));
        DWORD rate = caps.dwFormats & WAVE_FORMAT_48S16 ? 48000 : 44100;
        WAVEFORMATEX fmt={WAVE_FORMAT_PCM,2,rate,rate*4,4,16,0};
        HWAVEOUT out;
        if (caps.dwFormats & (WAVE_FORMAT_48S16 | WAVE_FORMAT_4S16)) {
            CHECK(!waveOutOpen(&out,0,&fmt,0,0,0));
            DWORD volume=0;
            CHECK(!waveOutGetVolume(out,&volume) && volume==0xffffffff);
            CHECK(!set(out,0x3333aaaa) && !waveOutGetVolume(out,&volume) && volume==0x3333aaaa);
            CHECK(!waveOutClose(out) && set(out,0)==MMSYSERR_INVALHANDLE);
        }
    }
    HMODULE xa = LoadLibraryA("xaudio2_9redist.dll");
    typedef HRESULT (WINAPI *Create)(void **,UINT32,UINT32);
    Create create=(Create)(uintptr_t)GetProcAddress(xa,"XAudio2Create");
    void **engine=NULL;
    CHECK(xa && create && create(NULL,0,0)==E_POINTER);
    CHECK(!create((void **)&engine,0,0) && engine);
    CHECK(!((ULONG (WINAPI *)(void *))(*(void ***)engine)[2])(engine));
    return 0x41565254;
}
