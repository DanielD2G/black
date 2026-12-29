#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <stdint.h>

#define CHECK(op) do { \
    HRESULT hr = (op); \
    if (hr) return ((uint64_t)__LINE__ << 32) | (unsigned)hr; \
} while (0)
#define EXPECT(x) do { if (!(x)) return ((uint64_t)__LINE__ << 32) | 0xdead; } while (0)

uint64_t entry(void) {
    IMMDeviceEnumerator *devices = NULL;
    IMMDevice *dev = NULL;
    IAudioClient *client = NULL;
    IAudioRenderClient *render = NULL;
    WAVEFORMATEX *mix = NULL, *alt = NULL;
    CHECK(CoInitializeEx(NULL, COINIT_MULTITHREADED));
    CHECK(CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                           &IID_IMMDeviceEnumerator, (void **)&devices));
    CHECK(IMMDeviceEnumerator_GetDefaultAudioEndpoint(devices, eRender, eConsole, &dev));
    IPropertyStore *store = NULL;
    PROPVARIANT format = {0}, copy = {0};
    CHECK(IMMDevice_OpenPropertyStore(dev, STGM_READ, &store));
    CHECK(IPropertyStore_GetValue(store, &PKEY_AudioEngine_DeviceFormat, &format));
    EXPECT(format.vt == VT_BLOB && format.blob.cbSize == sizeof(WAVEFORMATEXTENSIBLE));
    CHECK(PropVariantCopy(&copy, &format));
    EXPECT(copy.vt == VT_BLOB && copy.blob.cbSize == format.blob.cbSize);
    EXPECT(copy.blob.pBlobData && copy.blob.pBlobData != format.blob.pBlobData);
    CHECK(PropVariantClear(&format));
    IPropertyStore_Release(store);
    CHECK(IMMDevice_Activate(dev, &IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&client));
    CHECK(IAudioClient_GetMixFormat(client, &mix));
    for (ULONG i = 0; i < copy.blob.cbSize; ++i)
        EXPECT(copy.blob.pBlobData[i] == ((BYTE *)mix)[i]);
    CHECK(PropVariantClear(&copy));
    CHECK(IAudioClient_IsFormatSupported(client, AUDCLNT_SHAREMODE_SHARED, mix, &alt));
    EXPECT(!alt);
    CHECK(IAudioClient_Initialize(client, AUDCLNT_SHAREMODE_SHARED,
                                  AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 853333, 0, mix, NULL));
    UINT32 cap, padding;
    CHECK(IAudioClient_GetBufferSize(client, &cap));
    EXPECT(cap && cap < (1u << 20));
    CHECK(IAudioClient_GetService(client, &IID_IAudioRenderClient, (void **)&render));
    EXPECT(IAudioClient_Start(client) == AUDCLNT_E_EVENTHANDLE_NOT_SET);
    BYTE *p;
    EXPECT(IAudioRenderClient_GetBuffer(render, cap + 1, &p) == AUDCLNT_E_BUFFER_TOO_LARGE);
    CHECK(IAudioRenderClient_GetBuffer(render, cap, &p));
    EXPECT(IAudioRenderClient_GetBuffer(render, 1, &p) == AUDCLNT_E_OUT_OF_ORDER);
    EXPECT(IAudioRenderClient_ReleaseBuffer(render, cap + 1, 0) == AUDCLNT_E_INVALID_SIZE);
    CHECK(IAudioRenderClient_ReleaseBuffer(render, cap, AUDCLNT_BUFFERFLAGS_SILENT));
    CHECK(IAudioClient_GetCurrentPadding(client, &padding));
    EXPECT(padding == cap);
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    EXPECT(event);
    CHECK(IAudioClient_SetEventHandle(client, event));
    CHECK(IAudioClient_Start(client));
    EXPECT(IAudioClient_Reset(client) == AUDCLNT_E_NOT_STOPPED);
#ifdef STARVE
    Sleep(300);
#endif
    UINT32 count = 0;
    for (unsigned i = 0; i < 32; ++i) {
        EXPECT(WaitForSingleObject(event, 1000) == WAIT_OBJECT_0);
        CHECK(IAudioClient_GetCurrentPadding(client, &padding));
        EXPECT(padding < cap);
        CHECK(IAudioRenderClient_GetBuffer(render, cap - padding, &p));
        EXPECT(p);
        if (i & 1) {
            for (unsigned n = 0; n < (cap - padding) * mix->nBlockAlign; ++n)
                p[n] = 0;
            CHECK(IAudioRenderClient_ReleaseBuffer(render, cap - padding, 0));
        } else {
            CHECK(IAudioRenderClient_ReleaseBuffer(render, cap - padding,
                                                  AUDCLNT_BUFFERFLAGS_SILENT));
        }
        count++;
    }
    CHECK(IAudioClient_Stop(client));
    CHECK(IAudioClient_Reset(client));
    CHECK(IAudioClient_GetCurrentPadding(client, &padding));
    EXPECT(!padding);
    IAudioRenderClient_Release(render);
    IAudioClient_Release(client);
    IMMDevice_Release(dev);
    IMMDeviceEnumerator_Release(devices);
    CloseHandle(event);
    CoTaskMemFree(mix);
    CoUninitialize();
    return 0xaa000000 | count;
}
