#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define DIRECTSOUND_VERSION 0x0900
#include <windows.h>
#include <initguid.h>
#include <mmreg.h>
#include <dsound.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static GUID playback;
static BOOL CALLBACK enumerate(GUID *id, const WCHAR *name, const WCHAR *module, void *ctx) {
    unsigned *count = ctx;
    if (!name || !name[0] || !module) return FALSE;
    if ((*count == 0) != (id == NULL)) return FALSE;
    if (id) playback = *id;
    return ++*count < 2;
}

uint64_t entry(void) {
    IDirectSound *legacy;
    IDirectSound8 *device;
    DSCAPS caps = { .dwSize = sizeof(caps) };
    unsigned count = 0;
    CHECK(!CoInitializeEx(NULL, COINIT_MULTITHREADED));
    CHECK(!CoCreateInstance(&CLSID_DirectSound8, NULL, CLSCTX_INPROC_SERVER,
                            &IID_IDirectSound8, (void **)&device));
    CHECK(IDirectSound8_GetCaps(device, &caps) == DSERR_UNINITIALIZED);
    CHECK(!DirectSoundEnumerateW(enumerate, &count));
    if (!count && IDirectSound8_Initialize(device, NULL) == DSERR_NODRIVER) {
        IDirectSound8_Release(device);
        CoUninitialize();
        return 0x88780078;
    }
    CHECK(count == 2);
    GUID id;
    CHECK(!GetDeviceID(&DSDEVID_DefaultPlayback, &id));
    CHECK(id.Data1 == playback.Data1 && id.Data4[7] == playback.Data4[7]);
    CHECK(!IDirectSound8_Initialize(device, &playback));
    CHECK(IDirectSound8_Initialize(device, NULL) == DSERR_ALREADYINITIALIZED);
    CHECK(!IDirectSound8_GetCaps(device, &caps) && caps.dwPrimaryBuffers == 1);
    CHECK(!DirectSoundCreate(NULL, &legacy, NULL));
    void *invalid = (void *)1;
    CHECK(IDirectSound_QueryInterface(legacy, &IID_IDirectSound8, &invalid) == E_NOINTERFACE && !invalid);
    CHECK(!IDirectSound_Release(legacy));
    CHECK(!DirectSoundCreate8(NULL, (IDirectSound8 **)&invalid, NULL));
    CHECK(!IDirectSound8_Release((IDirectSound8 *)invalid));

    IDirectSoundBuffer *primary;
    IDirectSound3DListener *listener;
    DSBUFFERDESC desc = { .dwSize = sizeof(desc), .dwFlags = DSBCAPS_PRIMARYBUFFER | DSBCAPS_CTRL3D };
    CHECK(!IDirectSound8_CreateSoundBuffer(device, &desc, &primary, NULL));
    CHECK(!IDirectSoundBuffer_QueryInterface(primary, &IID_IDirectSound3DListener, (void **)&listener));
    CHECK(!IDirectSound3DListener_SetOrientation(listener, 0, 0, 1, 0, 1, 0, DS3D_DEFERRED));
    CHECK(!IDirectSound3DListener_CommitDeferredSettings(listener));
    D3DVECTOR place = {0};
    CHECK(!IDirectSound3DListener_SetPosition(listener, 1, -2, 3, DS3D_IMMEDIATE));
    CHECK(!IDirectSound3DListener_GetPosition(listener, &place) && place.x == 1 && place.y == -2 && place.z == 3);
    CHECK(!IDirectSound3DListener_Release(listener));
    CHECK(!IDirectSoundBuffer_Release(primary));
    // The description of DirectX 6 and earlier ends before the 3D algorithm.
    DSBUFFERDESC1 early = { .dwSize = sizeof(early), .dwFlags = DSBCAPS_PRIMARYBUFFER };
    CHECK(!IDirectSound8_CreateSoundBuffer(device, (DSBUFFERDESC *)&early, &primary, NULL));
    CHECK(!IDirectSoundBuffer_Release(primary));
    // It can be the last thing before memory that is not there.
    char *page = VirtualAlloc(NULL, 0x2000, MEM_RESERVE, PAGE_NOACCESS);
    CHECK(VirtualAlloc(page, 0x1000, MEM_COMMIT, PAGE_READWRITE) == page);
    DSBUFFERDESC1 *last = (DSBUFFERDESC1 *)(page + 0x1000) - 1;
    *last = early;
    CHECK(!IDirectSound8_CreateSoundBuffer(device, (DSBUFFERDESC *)last, &primary, NULL));
    CHECK(!IDirectSoundBuffer_Release(primary));
    early.dwSize -= 4;
    CHECK(IDirectSound8_CreateSoundBuffer(device, (DSBUFFERDESC *)&early, &primary, NULL) == DSERR_INVALIDPARAM);

    IMMDeviceEnumerator *enumerator;
    IMMDevice *endpoint;
    IAudioClient *client;
    IAudioCaptureClient *capture;
    WAVEFORMATEX *mix;
    CHECK(!CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                            &IID_IMMDeviceEnumerator, (void **)&enumerator));
    CHECK(!IMMDeviceEnumerator_GetDefaultAudioEndpoint(enumerator, eRender, eConsole, &endpoint));
    CHECK(!IMMDevice_Activate(endpoint, &IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&client));
    CHECK(!IAudioClient_GetMixFormat(client, &mix));
    CHECK(!IAudioClient_Initialize(client, AUDCLNT_SHAREMODE_SHARED,
          AUDCLNT_STREAMFLAGS_LOOPBACK, 2000000, 0, mix, NULL));
    CHECK(!IAudioClient_GetService(client, &IID_IAudioCaptureClient, (void **)&capture));
    CHECK(!IAudioClient_Start(client));

    WAVEFORMATEX pcm = {WAVE_FORMAT_PCM, 1, mix->nSamplesPerSec, 2 * mix->nSamplesPerSec, 2, 16, 0};
    const DWORD frames = pcm.nSamplesPerSec / 25;
    desc.dwFlags = DSBCAPS_CTRLDEFAULT | DSBCAPS_CTRLPOSITIONNOTIFY | DSBCAPS_CTRLFX;
    desc.dwBufferBytes = frames * 2;
    desc.lpwfxFormat = &pcm;
    IDirectSoundBuffer *a, *b;
    CHECK(!IDirectSound8_CreateSoundBuffer(device, &desc, &a, NULL));
    CHECK(!IDirectSound8_DuplicateSoundBuffer(device, a, &b));
    void *first, *second;
    DWORD n, m;
    IDirectSoundBuffer *placed;
    IDirectSound3DBuffer *source;
    float distance = 0;
    desc.dwFlags = DSBCAPS_CTRL3D;
    CHECK(!IDirectSound8_CreateSoundBuffer(device, &desc, &placed, NULL));
    CHECK(!IDirectSoundBuffer_QueryInterface(placed, &IID_IDirectSound3DBuffer, (void **)&source));
    CHECK(!IDirectSound3DBuffer_SetPosition(source, -4, 5, 6, DS3D_IMMEDIATE));
    CHECK(!IDirectSound3DBuffer_SetMinDistance(source, 2, DS3D_IMMEDIATE));
    CHECK(!IDirectSound3DBuffer_GetPosition(source, &place) && place.x == -4 && place.y == 5 && place.z == 6);
    CHECK(!IDirectSound3DBuffer_GetMinDistance(source, &distance) && distance == 2);
    CHECK(!IDirectSound3DBuffer_Release(source));
    CHECK(!IDirectSoundBuffer_Release(placed));
    CHECK(!IDirectSoundBuffer_Lock(a, 8, 0, &first, &n, &second, &m, DSBLOCK_ENTIREBUFFER));
    CHECK(n == frames * 2 - 8 && m == 8);
    for (DWORD i = 0; i < frames; ++i) {
        short *part = i < 4 ? second : first;
        part[i < 4 ? i : i - 4] = (i & 32) ? 64 : -64;
    }
    CHECK(!IDirectSoundBuffer_Unlock(a, first, n, second, m));
    CHECK(!IDirectSoundBuffer_Release(a));
    CHECK(!IDirectSoundBuffer_SetFrequency(b, DSBFREQUENCY_ORIGINAL));
    CHECK(!IDirectSoundBuffer_SetPan(b, DSBPAN_CENTER));
    CHECK(!IDirectSoundBuffer_SetVolume(b, 0));

    IDirectSoundBuffer8 *fx;
    IDirectSoundFXEcho *echo;
    DSEFFECTDESC desc_fx = { .dwSize = sizeof(desc_fx), .guidDSFXClass = GUID_DSFX_STANDARD_ECHO };
    DSFXEcho settings = {50.f, 0.f, 250.f, 250.f, 0};
    DWORD code = 0;
    CHECK(!IDirectSoundBuffer_QueryInterface(b, &IID_IDirectSoundBuffer8, (void **)&fx));
    CHECK(!IDirectSoundBuffer8_SetFX(fx, 1, &desc_fx, &code) && code == DSFXR_LOCSOFTWARE);
    CHECK(!IDirectSoundBuffer8_GetObjectInPath(fx, &GUID_All_Objects, 0,
                                              &IID_IDirectSoundFXEcho, (void **)&echo));
    CHECK(!IDirectSoundFXEcho_SetAllParameters(echo, &settings));
    settings.fLeftDelay = 0;
    CHECK(!IDirectSoundFXEcho_GetAllParameters(echo, &settings) && settings.fLeftDelay == 250.f);
    CHECK(!IDirectSoundFXEcho_Release(echo));
    CHECK(IDirectSoundBuffer8_Release(fx) == 1);

    IDirectSoundNotify *notify;
    DSBPOSITIONNOTIFY events[2] = {
        {0, CreateEventW(NULL, FALSE, FALSE, NULL)},
        {DSBPN_OFFSETSTOP, CreateEventW(NULL, FALSE, FALSE, NULL)}
    };
    CHECK(!IDirectSoundBuffer_QueryInterface(b, &IID_IDirectSoundNotify, (void **)&notify));
    // The second one is not there.
    DSBPOSITIONNOTIFY *short_of = (DSBPOSITIONNOTIFY *)(page + 0x1000) - 1;
    *short_of = events[0];
    CHECK(IDirectSoundNotify_SetNotificationPositions(notify, 2, short_of) == DSERR_INVALIDPARAM);
    CHECK(VirtualFree(page, 0, MEM_RELEASE));
    CHECK(!IDirectSoundNotify_SetNotificationPositions(notify, 2, events));
    CHECK(!IDirectSoundNotify_Release(notify));
    CHECK(!IDirectSoundBuffer_Play(b, 0, 0, 0));
    CHECK(WaitForSingleObject(events[0].hEventNotify, 2000) == WAIT_OBJECT_0);
    CHECK(WaitForSingleObject(events[1].hEventNotify, 2000) == WAIT_OBJECT_0);
    DWORD status;
    CHECK(!IDirectSoundBuffer_GetStatus(b, &status) && !status);
    unsigned total = 0;
    while (total < frames) {
        BYTE *packet;
        DWORD flags;
        UINT32 size;
        CHECK(!IAudioCaptureClient_GetBuffer(capture, &packet, &size, &flags, NULL, NULL));
        CHECK(size && total + size <= frames && !(flags & AUDCLNT_BUFFERFLAGS_SILENT));
        for (UINT32 i = 0; i < size; ++i) {
            float expected = ((total + i) & 32) ? 0.0009765625f : -0.0009765625f;
            for (WORD c = 0; c < mix->nChannels; ++c)
                CHECK(((float *)packet)[i * mix->nChannels + c] == expected);
        }
        CHECK(!IAudioCaptureClient_ReleaseBuffer(capture, size));
        total += size;
    }
    CHECK(!IAudioClient_Stop(client));
    IAudioCaptureClient_Release(capture);
    IAudioClient_Release(client);
    CoTaskMemFree(mix);
    IMMDevice_Release(endpoint);
    IMMDeviceEnumerator_Release(enumerator);
    CloseHandle(events[0].hEventNotify);
    CloseHandle(events[1].hEventNotify);
    CHECK(!IDirectSoundBuffer_Release(b));
    CHECK(!IDirectSound8_Release(device));
    CoUninitialize();
    return 220;
}
