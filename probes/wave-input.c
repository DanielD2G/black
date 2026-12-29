#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

uint64_t entry(void) {
    WAVEFORMATEX fmt = {WAVE_FORMAT_PCM, 1, 48000, 96000, 2, 16, 0};
    WAVEINCAPSW caps = {.wMid = 0x1234};
    HWAVEIN in = (HWAVEIN)(UINT_PTR)0x8833;
    WAVEHDR header = {0};
    MMTIME tm = {.wType = TIME_SAMPLES};
    UINT id = 45;
    CHAR a[4] = {0,0,0,7};
    WCHAR w[4] = {0,0,0,8};
    CHECK(!waveInGetNumDevs());
    CHECK(waveInGetDevCapsW(0, &caps, sizeof(caps)) == MMSYSERR_BADDEVICEID && caps.wMid == 0x1234);
    CHECK(waveInGetDevCapsA(0, NULL, 0) == MMSYSERR_INVALPARAM);
    CHECK(waveInOpen(NULL, WAVE_MAPPER, &fmt, 0, 0, WAVE_FORMAT_QUERY) == MMSYSERR_NODRIVER);
    CHECK(waveInOpen(&in, 0, &fmt, 0, 0, 0) == MMSYSERR_BADDEVICEID && (UINT_PTR)in == 0x8833);
    CHECK(waveInOpen(NULL, 0, &fmt, 0, 0, 0) == MMSYSERR_INVALPARAM);
    CHECK(waveInPrepareHeader(in, &header, sizeof(header)) == MMSYSERR_INVALHANDLE);
    CHECK(waveInUnprepareHeader(in, &header, sizeof(header)) == MMSYSERR_INVALHANDLE);
    CHECK(waveInAddBuffer(in, &header, sizeof(header)) == MMSYSERR_INVALHANDLE && !header.dwFlags);
    CHECK(waveInGetID(in, &id) == MMSYSERR_INVALHANDLE && id == 45);
    CHECK(waveInGetPosition(in, &tm, sizeof(tm)) == MMSYSERR_INVALHANDLE && tm.wType == TIME_SAMPLES);
    CHECK(waveInStart(in) == MMSYSERR_INVALHANDLE && waveInStop(in) == MMSYSERR_INVALHANDLE);
    CHECK(waveInReset(in) == MMSYSERR_INVALHANDLE && waveInClose(in) == MMSYSERR_INVALHANDLE);
    CHECK(!waveInGetErrorTextA(MMSYSERR_NODRIVER, a, 3) && a[0] && a[1] && !a[2] && a[3] == 7);
    CHECK(!waveOutGetErrorTextW(WAVERR_BADFORMAT, w, 3) && w[0] && w[1] && !w[2] && w[3] == 8);
    CHECK(waveOutGetErrorTextA(99, a, 3) == MMSYSERR_BADERRNUM);
    CHECK(waveInGetErrorTextW(99, NULL, 3) == MMSYSERR_INVALPARAM);
    return 0x617701;
}
