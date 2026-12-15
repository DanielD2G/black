#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

#ifdef BLACK_LOOPBACK_MEMORY
static float sample(unsigned i) {
    return (float)(i + 1) / 1048576.f;
}
#endif

uint64_t entry(void) {
    IMMDeviceEnumerator *devices;
    IMMDevice *device;
    IAudioClient *client;
    IAudioCaptureClient *capture;
    IAudioRenderClient *render = (void *)1;
    IAudioClock *clock;
    WAVEFORMATEX *mix;
    BYTE *data = (void *)1;
    UINT32 frames = 99, next;
    DWORD flags = 99;
    UINT64 pos = 99, qpc = 99, freq;
    CHECK(!CoInitializeEx(NULL, COINIT_MULTITHREADED));
    CHECK(!CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                            &IID_IMMDeviceEnumerator, (void **)&devices));
    HRESULT hr = IMMDeviceEnumerator_GetDefaultAudioEndpoint(devices, eRender, eConsole, &device);
#ifndef BLACK_LOOPBACK_MEMORY
    if (hr == HRESULT_FROM_WIN32(ERROR_NOT_FOUND)) {
        IMMDeviceEnumerator_Release(devices);
        CoUninitialize();
        return 0x617719;
    }
#endif
    CHECK(!hr);
    CHECK(!IMMDevice_Activate(device, &IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&client));
    CHECK(!IAudioClient_GetMixFormat(client, &mix));
    CHECK(!IAudioClient_Initialize(client, AUDCLNT_SHAREMODE_SHARED,
          AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 2000000, 0, mix, NULL));
    CHECK(IAudioClient_GetService(client, &IID_IAudioRenderClient, (void **)&render)
          == AUDCLNT_E_WRONG_ENDPOINT_TYPE && !render);
    CHECK(!IAudioClient_GetService(client, &IID_IAudioCaptureClient, (void **)&capture));
    CHECK(!IAudioClient_GetService(client, &IID_IAudioClock, (void **)&clock));
    CHECK(!IAudioClock_GetFrequency(clock, &freq) && freq == mix->nAvgBytesPerSec);
    CHECK(IAudioClient_Start(client) == AUDCLNT_E_EVENTHANDLE_NOT_SET);
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    CHECK(event && !IAudioClient_SetEventHandle(client, event));
    CHECK(!IAudioClient_Start(client));
    CHECK(!IAudioCaptureClient_GetNextPacketSize(capture, &next) && !next);
    CHECK(IAudioCaptureClient_GetBuffer(capture, &data, &frames, &flags, &pos, &qpc)
          == AUDCLNT_S_BUFFER_EMPTY);
    CHECK(!data && !frames && flags == 99 && pos == 99 && qpc == 99);
    CHECK(WaitForSingleObject(event, 0) == WAIT_TIMEOUT);
#ifdef BLACK_LOOPBACK_MEMORY
    IAudioClient *output;
    CHECK(mix->nChannels == 2 && mix->wBitsPerSample == 32);
    CHECK(!IMMDevice_Activate(device, &IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&output));
    CHECK(!IAudioClient_Initialize(output, AUDCLNT_SHAREMODE_SHARED, 0, 1000000, 0, mix, NULL));
    void *wrong = (void *)1;
    CHECK(IAudioClient_GetService(output, &IID_IAudioCaptureClient, &wrong)
          == AUDCLNT_E_WRONG_ENDPOINT_TYPE && !wrong);
    CHECK(!IAudioClient_GetService(output, &IID_IAudioRenderClient, (void **)&render));
    CHECK(!IAudioRenderClient_GetBuffer(render, 2048, &data));
    for (unsigned i = 0; i < 2048; ++i) {
        float l = sample(i);
        ((float *)data)[2 * i] = l;
        ((float *)data)[2 * i + 1] = -0.5f * l;
    }
    CHECK(!IAudioRenderClient_ReleaseBuffer(render, 2048, 0));
    CHECK(!IAudioCaptureClient_GetNextPacketSize(capture, &next) && !next);
    CHECK(!IAudioClient_Start(output));
    unsigned total = 0;
    UINT64 last = 0;
    while (total < 2048) {
        CHECK(!IAudioCaptureClient_GetNextPacketSize(capture, &next));
        if (!next) {
            CHECK(WaitForSingleObject(event, 2000) == WAIT_OBJECT_0);
            continue;
        }
        CHECK(!IAudioCaptureClient_GetBuffer(capture, &data, &frames, &flags, &pos, &qpc));
        CHECK(data && pos == total && qpc >= last && frames == next && total + frames <= 2048);
        CHECK(!(flags & AUDCLNT_BUFFERFLAGS_SILENT));
        last = qpc;
        CHECK(!IAudioCaptureClient_ReleaseBuffer(capture, 0));
        CHECK(!IAudioCaptureClient_GetBuffer(capture, &data, &frames, &flags, &pos, &qpc));
        CHECK(qpc == last && pos == total && frames == next);
        for (unsigned i = 0; i < frames; ++i) {
            float l = sample(total + i);
            CHECK(((float *)data)[2 * i] == l && ((float *)data)[2 * i + 1] == -0.5f * l);
        }
        CHECK(IAudioCaptureClient_ReleaseBuffer(capture, frames + 1) == AUDCLNT_E_INVALID_SIZE);
        CHECK(!IAudioCaptureClient_ReleaseBuffer(capture, frames));
        total += frames;
    }
    CHECK(!IAudioClient_Stop(output));
    CHECK(!IAudioClock_GetPosition(clock, &pos, &qpc) && pos == total * mix->nBlockAlign);
    CHECK(!IAudioCaptureClient_GetNextPacketSize(capture, &next) && !next);
    IAudioRenderClient_Release(render);
    IAudioClient_Release(output);
#endif
    CHECK(!IAudioClient_Stop(client));
    CHECK(!IAudioClient_Reset(client));
    IAudioClock_Release(clock);
    IAudioCaptureClient_Release(capture);
    IAudioClient_Release(client);
    IMMDevice_Release(device);
    IMMDeviceEnumerator_Release(devices);
    CoTaskMemFree(mix);
    CloseHandle(event);
    CoUninitialize();
#ifdef BLACK_LOOPBACK_MEMORY
    return 0x61771a;
#else
    return 0x617719;
#endif
}
