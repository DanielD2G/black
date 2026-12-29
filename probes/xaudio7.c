// XAudio 2.7, which programs make through COM. mingw-w64 only declares later
// versions: this one has three more methods in the table of the engine, a
// device by its number, and no flags in GetState.
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <objbase.h>
#include <xaudio2.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

static const GUID class7 = {0x5a508685, 0xa254, 0x4fba, {0x9b, 0x82, 0x9a, 0x24, 0xb0, 0x03, 0x06, 0xaf}};
static const GUID engine7 = {0x8bcf1f58, 0x9fe7, 0x4583, {0x8a, 0xc6, 0xe2, 0xad, 0xc4, 0x65, 0xc8, 0xbb}};

typedef struct Engine Engine;
typedef struct Source Source;
typedef struct Master Master;
struct Engine {
    struct {
        HRESULT (WINAPI *QueryInterface)(Engine *, const GUID *, void **);
        ULONG (WINAPI *AddRef)(Engine *);
        ULONG (WINAPI *Release)(Engine *);
        HRESULT (WINAPI *GetDeviceCount)(Engine *, UINT32 *);
        HRESULT (WINAPI *GetDeviceDetails)(Engine *, UINT32, void *);
        HRESULT (WINAPI *Initialize)(Engine *, UINT32, UINT32);
        HRESULT (WINAPI *RegisterForCallbacks)(Engine *, IXAudio2EngineCallback *);
        void (WINAPI *UnregisterForCallbacks)(Engine *, IXAudio2EngineCallback *);
        HRESULT (WINAPI *CreateSourceVoice)(Engine *, Source **, const WAVEFORMATEX *, UINT32, float,
                                            IXAudio2VoiceCallback *, const XAUDIO2_VOICE_SENDS *, void *);
        HRESULT (WINAPI *CreateSubmixVoice)(Engine *, IXAudio2SubmixVoice **, UINT32, UINT32, UINT32, UINT32,
                                            const XAUDIO2_VOICE_SENDS *, void *);
        HRESULT (WINAPI *CreateMasteringVoice)(Engine *, Master **, UINT32, UINT32, UINT32, UINT32, void *);
        HRESULT (WINAPI *StartEngine)(Engine *);
        void (WINAPI *StopEngine)(Engine *);
        HRESULT (WINAPI *CommitChanges)(Engine *, UINT32);
        void (WINAPI *GetPerformanceData)(Engine *, XAUDIO2_PERFORMANCE_DATA *);
        void (WINAPI *SetDebugConfiguration)(Engine *, const void *, void *);
    } *table;
};
struct Source {
    struct {
        void *GetVoiceDetails;
        HRESULT (WINAPI *SetOutputVoices)(Source *, const XAUDIO2_VOICE_SENDS *);
        void *middle[10];
        HRESULT (WINAPI *SetVolume)(Source *, float, UINT32);
        void (WINAPI *GetVolume)(Source *, float *);
        void *channels[2];
        HRESULT (WINAPI *SetOutputMatrix)(Source *, void *, UINT32, UINT32, const float *, UINT32);
        void (WINAPI *GetOutputMatrix)(Source *, void *, UINT32, UINT32, float *);
        void (WINAPI *DestroyVoice)(Source *);
        HRESULT (WINAPI *Start)(Source *, UINT32, UINT32);
        HRESULT (WINAPI *Stop)(Source *, UINT32, UINT32);
        HRESULT (WINAPI *SubmitSourceBuffer)(Source *, const XAUDIO2_BUFFER *, const void *);
        HRESULT (WINAPI *FlushSourceBuffers)(Source *);
        HRESULT (WINAPI *Discontinuity)(Source *);
        HRESULT (WINAPI *ExitLoop)(Source *, UINT32);
        void (WINAPI *GetState)(Source *, XAUDIO2_VOICE_STATE *);
        HRESULT (WINAPI *SetFrequencyRatio)(Source *, float, UINT32);
        void (WINAPI *GetFrequencyRatio)(Source *, float *);
    } *table;
};
struct Master {
    struct {
        void *before[18];
        void (WINAPI *DestroyVoice)(Master *);
    } *table;
};

static short samples[256];
static char tag;
static volatile unsigned starts, ends, streams, passes, failed;

static void WINAPI pass_start(IXAudio2EngineCallback *self);
static void WINAPI pass_end(IXAudio2EngineCallback *self);
static void WINAPI critical(IXAudio2EngineCallback *self, HRESULT hr) { (void)self; (void)hr; failed = 1; }
static IXAudio2EngineCallbackVtbl engine_calls = {pass_start, pass_end, critical};
static IXAudio2EngineCallback engine_callback = {&engine_calls};
static void WINAPI pass_start(IXAudio2EngineCallback *self) { if (self != &engine_callback) failed = 2; ++passes; }
static void WINAPI pass_end(IXAudio2EngineCallback *self) { if (self != &engine_callback) failed = 3; }

static IXAudio2VoiceCallback callback;
static void WINAPI voice_start(IXAudio2VoiceCallback *self, UINT32 needed) { (void)needed; if (self != &callback) failed = 4; }
static void WINAPI voice_end(IXAudio2VoiceCallback *self) { if (self != &callback) failed = 5; }
static void WINAPI stream_end(IXAudio2VoiceCallback *self) { if (self != &callback) failed = 6; ++streams; }
static void WINAPI buffer_start(IXAudio2VoiceCallback *self, void *context) {
    if (self != &callback || context != &tag) failed = 7;
    ++starts;
}
static void WINAPI buffer_end(IXAudio2VoiceCallback *self, void *context) {
    if (self != &callback || context != &tag) failed = 8;
    ++ends;
}
static void WINAPI voice_error(IXAudio2VoiceCallback *self, void *context, HRESULT hr) {
    (void)self; (void)context; (void)hr;
    failed = 9;
}
static IXAudio2VoiceCallbackVtbl calls = {
    voice_start, voice_end, stream_end, buffer_start, buffer_end, buffer_start, voice_error
};
static IXAudio2VoiceCallback callback = {&calls};

static uintptr_t stack(void) {
    uintptr_t value;
#ifdef _WIN64
    __asm__ volatile("movq %%rsp,%0" : "=r"(value));
#else
    __asm__ volatile("movl %%esp,%0" : "=r"(value));
#endif
    return value;
}

uint64_t entry(void) {
    Engine *engine;
    Source *source;
    Master *master;
    IXAudio2SubmixVoice *bus;
    static struct { UINT32 role[267]; UINT32 guard; } details;
    _Static_assert(sizeof(details) == 1068 + 4, "XAUDIO2_DEVICE_DETAILS and a guard");
    CHECK(!CoInitializeEx(NULL, COINIT_MULTITHREADED));
    CHECK(!CoCreateInstance(&class7, NULL, CLSCTX_INPROC_SERVER, &engine7, (void **)&engine));
    UINT32 count = 0;
    CHECK(!engine->table->GetDeviceCount(engine, &count) && count == 1);
    details.guard = 0x12345678;
    CHECK(!engine->table->GetDeviceDetails(engine, 0, &details) && details.guard == 0x12345678);
    CHECK(engine->table->CreateMasteringVoice(engine, &master, 2, 0, 0, 0, NULL) == XAUDIO2_E_INVALID_CALL);
    CHECK(!engine->table->Initialize(engine, 0, XAUDIO2_DEFAULT_PROCESSOR));
    CHECK(!engine->table->RegisterForCallbacks(engine, &engine_callback));
    CHECK(!engine->table->CreateMasteringVoice(engine, &master, 2, 48000, 0, 0, NULL));
    CHECK(!engine->table->CreateSubmixVoice(engine, &bus, 2, 48000, 0, 0, NULL, NULL));
    XAUDIO2_SEND_DESCRIPTOR send = {0, (IXAudio2Voice *)bus};
    XAUDIO2_VOICE_SENDS sends = {1, &send};
    WAVEFORMATEX fmt = {WAVE_FORMAT_PCM, 1, 48000, 96000, 2, 16, 0};
    CHECK(!engine->table->CreateSourceVoice(engine, &source, &fmt, 0, 2.f, &callback, &sends, NULL));
    float gains[2] = {0.5f, -0.25f}, matrix[2] = {0};
    CHECK(!source->table->SetOutputMatrix(source, bus, 1, 2, gains, 0));
    source->table->GetOutputMatrix(source, bus, 1, 2, matrix);
    CHECK(matrix[0] == 0.5f && matrix[1] == -0.25f);
    XAUDIO2_BUFFER buf = {.Flags = XAUDIO2_END_OF_STREAM, .AudioBytes = sizeof(samples),
                          .pAudioData = (BYTE *)samples, .pContext = &tag};
    CHECK(!source->table->SubmitSourceBuffer(source, &buf, NULL));
    XAUDIO2_VOICE_STATE state = {0};
    uintptr_t before = stack();
    for (int i = 0; i < 100; ++i) source->table->GetState(source, &state);
    uintptr_t after = stack();
    CHECK(before - after + 64 < 128);
    CHECK(state.BuffersQueued == 1 && state.pCurrentBufferContext == &tag && !state.SamplesPlayed);
    CHECK(!source->table->SetVolume(source, 0, 0));
    CHECK(!source->table->Start(source, 0, 0));
    for (ULONGLONG deadline = GetTickCount64() + 2000; !streams; Sleep(1)) CHECK(GetTickCount64() < deadline);
    CHECK(starts == 1 && ends == 1 && streams == 1 && passes);
    source->table->GetState(source, &state);
    CHECK(!state.BuffersQueued && !state.pCurrentBufferContext);
    CHECK(!failed);
    source->table->DestroyVoice(source);
    IXAudio2SubmixVoice_DestroyVoice(bus);
    master->table->DestroyVoice(master);
    engine->table->UnregisterForCallbacks(engine, &engine_callback);
    CHECK(!engine->table->Release(engine));
    CoUninitialize();
    return 0x58413237;
}
