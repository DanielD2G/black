#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

#ifdef BLACK_WAVE_RENDER
static short samples[1024 * 2];
static WAVEHDR headers[2];
static volatile unsigned opened, closed, done, failed;
static HANDLE event;
static WNDCLASSEXW wc;

static LRESULT CALLBACK proc(HWND w, UINT m, WPARAM a, LPARAM b) {
    return DefWindowProcW(w, m, a, b);
}

static void CALLBACK notice(HWAVEOUT h, UINT message, DWORD_PTR instance,
                            DWORD_PTR value, DWORD_PTR reserved) {
    if (!h || instance != (DWORD_PTR)UINT64_C(0x1234567887654321) || reserved) failed = 1;
    if (message == WOM_OPEN && !value) opened++;
    else if (message == WOM_CLOSE && !value) closed++;
    else if (message == WOM_DONE) {
        const WAVEHDR *p = (const WAVEHDR *)value;
        if (p != headers + (done & 1) || !(p->dwFlags & WHDR_DONE) ||
            (p->dwFlags & WHDR_INQUEUE)) failed = 2;
        if (++done == 2) SetEvent(event);
    } else failed = 3;
    SetLastError(0x9988);
}
#endif

uint64_t entry(void) {
    HWAVEOUT h = NULL;
    WAVEFORMATEX fmt = {WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
    WAVEOUTCAPSA caps = {0};
    WAVEOUTCAPSW wide = {0};
    CHECK(waveOutGetDevCapsA(0x1234, &caps, sizeof(caps)) == MMSYSERR_BADDEVICEID);
    CHECK(waveOutOpen(NULL, WAVE_MAPPER, &fmt, 0, 0, 0) == MMSYSERR_INVALPARAM);
    CHECK(waveOutOpen(&h, 321, &fmt, 0, 0, WAVE_FORMAT_QUERY) == MMSYSERR_BADDEVICEID);
    CHECK(waveOutClose(NULL) == MMSYSERR_INVALHANDLE);
    CHECK(waveOutReset(NULL) == MMSYSERR_INVALHANDLE);
    if (!waveOutGetNumDevs()) {
        CHECK(waveOutGetDevCapsW(0, &wide, sizeof(wide)) == MMSYSERR_BADDEVICEID);
        CHECK(waveOutOpen(NULL, WAVE_MAPPER, &fmt, 0, 0, WAVE_FORMAT_QUERY) == MMSYSERR_NODRIVER);
#ifdef BLACK_WAVE_RENDER
        return __LINE__;
#else
        return 0x617702;
#endif
    }
    CHECK(!waveOutGetDevCapsW(0, &wide, sizeof(wide)) && wide.wChannels && wide.szPname[0]);
    CHECK(!waveOutGetDevCapsA(WAVE_MAPPER, &caps, sizeof(caps)) && caps.wChannels && caps.szPname[0]);
    fmt.nBlockAlign = 1;
    CHECK(waveOutOpen(NULL, 0, &fmt, 0, 0, WAVE_FORMAT_QUERY) == WAVERR_BADFORMAT);
#ifndef BLACK_WAVE_RENDER
    return 0x617702;
#else
    fmt.nBlockAlign = 4;
    // Only the rate of the device plays.
    while (waveOutOpen(NULL, WAVE_MAPPER, &fmt, 0, 0, WAVE_FORMAT_QUERY)) {
        CHECK(fmt.nSamplesPerSec == 48000);
        fmt.nSamplesPerSec = 44100;
        fmt.nAvgBytesPerSec = 176400;
    }
    event = CreateEventW(NULL, FALSE, FALSE, NULL);
    CHECK(event);
    SetLastError(0x1234);
    CHECK(!waveOutOpen(&h, 0, &fmt, (DWORD_PTR)notice, (DWORD_PTR)UINT64_C(0x1234567887654321), CALLBACK_FUNCTION));
    CHECK(opened == 1 && h && !failed && GetLastError() == 0x1234);
    UINT id = 9;
    CHECK(!waveOutGetID(h, &id) && !id);
    CHECK(!waveOutPause(h));
#ifdef BLACK_WAVE_MEMORY
    for (int i = 0; i < 1024; i++) {
        samples[i * 2] = i & 1 ? 32 : -32;
        samples[i * 2 + 1] = i & 1 ? -16 : 16;
    }
#endif
    for (int i = 0; i < 2; i++) {
        WAVEHDR *p = &headers[i];
        p->lpData = (LPSTR)(samples + i * 1024);
        p->dwBufferLength = 2048;
        CHECK(waveOutWrite(h, p, sizeof(*p)) == WAVERR_UNPREPARED);
        CHECK(!waveOutPrepareHeader(h, p, sizeof(*p)) && p->dwFlags == WHDR_PREPARED);
        p->dwFlags |= WHDR_BEGINLOOP;
        CHECK(waveOutWrite(h, p, sizeof(*p)) == MMSYSERR_NOTSUPPORTED && !(p->dwFlags & WHDR_INQUEUE));
        p->dwFlags &= ~WHDR_BEGINLOOP;
        p->dwBufferLength -= 1;
        CHECK(waveOutWrite(h, p, sizeof(*p)) == MMSYSERR_INVALPARAM);
        p->dwBufferLength += 1;
        CHECK(!waveOutWrite(h, p, sizeof(*p)) && (p->dwFlags & WHDR_INQUEUE));
        CHECK(waveOutWrite(h, p, sizeof(*p)) == WAVERR_STILLPLAYING);
        CHECK(waveOutUnprepareHeader(h, p, sizeof(*p)) == WAVERR_STILLPLAYING);
    }
    HWAVEOUT other;
    CHECK(!waveOutOpen(&other, 0, &fmt, 0, 0, CALLBACK_NULL));
    CHECK(waveOutPrepareHeader(other, headers, sizeof(*headers)) == MMSYSERR_INVALHANDLE);
    CHECK(headers[0].dwFlags & WHDR_INQUEUE);
    CHECK(!waveOutClose(other));
    MMTIME tm = {.wType = TIME_SAMPLES};
    CHECK(waveOutGetPosition(h, &tm, sizeof(tm) - 1) == MMSYSERR_ERROR);
    CHECK(!waveOutGetPosition(h, &tm, sizeof(tm)) && tm.u.sample == 0);
    CHECK(waveOutClose(h) == WAVERR_STILLPLAYING && !done);
    CHECK(!waveOutRestart(h));
    CHECK(WaitForSingleObject(event, 2000) == WAIT_OBJECT_0);
    CHECK(done == 2 && !failed);
    CHECK(!waveOutGetPosition(h, &tm, sizeof(tm)) && tm.wType == TIME_SAMPLES && tm.u.sample == 1024);
    tm.wType = TIME_MS;
    CHECK(!waveOutGetPosition(h, &tm, sizeof(tm)) && tm.wType == TIME_BYTES && tm.u.cb == 4096);
    CHECK(!waveOutPause(h) && !waveOutWrite(h, headers, sizeof(*headers)));
    CHECK(!waveOutReset(h) && done == 3 && !failed);
    CHECK(!waveOutGetPosition(h, &tm, sizeof(tm)) && !tm.u.cb);
    CHECK(!waveOutUnprepareHeader(h, headers, sizeof(*headers)));
    CHECK(!waveOutUnprepareHeader(h, headers + 1, sizeof(*headers)));
    CHECK(!waveOutClose(h) && closed == 1 && !failed);
    CHECK(!waveOutOpen(&h, WAVE_MAPPER, &fmt, (DWORD_PTR)event, 0, CALLBACK_EVENT));
    CHECK(WaitForSingleObject(event, 0) == WAIT_OBJECT_0);
    CHECK(!waveOutPrepareHeader(h, headers, sizeof(*headers)));
    CHECK(!waveOutWrite(h, headers, sizeof(*headers)));
    CHECK(WaitForSingleObject(event, 2000) == WAIT_OBJECT_0);
    CHECK((headers[0].dwFlags & WHDR_DONE) && !waveOutUnprepareHeader(h, headers, sizeof(*headers)));
    CHECK(!waveOutClose(h) && WaitForSingleObject(event, 0) == WAIT_OBJECT_0);
    CHECK(CloseHandle(event));

    MSG msg;
    CHECK(!waveOutOpen(&h, 0, &fmt, GetCurrentThreadId(), 0, CALLBACK_THREAD));
    CHECK(PeekMessageW(&msg, NULL, WOM_OPEN, WOM_OPEN, PM_REMOVE) && msg.wParam == (UINT_PTR)h && !msg.lParam);
    CHECK(!waveOutPrepareHeader(h, headers, sizeof(*headers)));
    CHECK(!waveOutWrite(h, headers, sizeof(*headers)));
    ULONGLONG until = GetTickCount64() + 2000;
    while (!(((volatile WAVEHDR *)headers)->dwFlags & WHDR_DONE)) CHECK(GetTickCount64() < until);
    CHECK(PeekMessageW(&msg, NULL, WOM_DONE, WOM_DONE, PM_REMOVE) && msg.lParam == (LONG_PTR)headers);
    CHECK(!waveOutUnprepareHeader(h, headers, sizeof(*headers)));
    CHECK(!waveOutClose(h));
    CHECK(PeekMessageW(&msg, NULL, WOM_CLOSE, WOM_CLOSE, PM_REMOVE));

    wc.cbSize = sizeof(wc);
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpfnWndProc = proc;
    wc.lpszClassName = L"WaveEvents";
    CHECK(RegisterClassExW(&wc));
    HWND w = CreateWindowExW(0, wc.lpszClassName, L"", 0, 0, 0, 0, 0, HWND_MESSAGE,
                             NULL, wc.hInstance, NULL);
    CHECK(w && !waveOutOpen(&h, 0, &fmt, (DWORD_PTR)w, 0, CALLBACK_WINDOW));
    CHECK(PeekMessageW(&msg, w, WOM_OPEN, WOM_OPEN, PM_REMOVE) && msg.wParam == (UINT_PTR)h);
    CHECK(!waveOutClose(h));
    CHECK(PeekMessageW(&msg, w, WOM_CLOSE, WOM_CLOSE, PM_REMOVE) && !msg.lParam);
    CHECK(DestroyWindow(w));
    return 0x617703;
#endif
}
