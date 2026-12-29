// x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -nostdlib -Wall -Wextra -Werror -Wl,--entry,entry,--no-insert-timestamp probes/xaudio.c -lxaudio2_9 -lkernel32 -o target/xaudio.exe
// Expected 0x58413239. Define BLACK_XAUDIO_RENDER to also run the mixer (0x58413252).
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <xaudio2.h>
#include <stdint.h>
#include <stddef.h>

#ifdef _WIN64
_Static_assert(sizeof(XAUDIO2_BUFFER) == 44 && offsetof(XAUDIO2_BUFFER, pContext) == 36, "buffer");
_Static_assert(sizeof(XAUDIO2_VOICE_STATE) == 20 && offsetof(XAUDIO2_VOICE_STATE, SamplesPlayed) == 12, "state");
_Static_assert(sizeof(XAUDIO2_VOICE_SENDS) == 12 && sizeof(XAUDIO2_SEND_DESCRIPTOR) == 12, "routing");
#else
_Static_assert(sizeof(XAUDIO2_BUFFER) == 36 && offsetof(XAUDIO2_BUFFER, pContext) == 32, "buffer");
_Static_assert(sizeof(XAUDIO2_VOICE_STATE) == 16 && offsetof(XAUDIO2_VOICE_STATE, SamplesPlayed) == 8, "state");
_Static_assert(sizeof(XAUDIO2_VOICE_SENDS) == 8 && sizeof(XAUDIO2_SEND_DESCRIPTOR) == 8, "routing");
#endif
_Static_assert(sizeof(XAUDIO2_PERFORMANCE_DATA) == 64, "performance");
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

static IXAudio2SourceVoice *source;
static volatile unsigned starts, ends, loops, streams, failed;
static short samples[4] = {1, 2, -1, -2};
static const uintptr_t tag = (uintptr_t)UINT64_C(0xcafe123456789000);

static void WINAPI pass_start(IXAudio2VoiceCallback *self, UINT32 needed) {
    (void)self;
    // A voice that has played everything keeps asking for more.
    if (needed && !streams) failed = 1;
}
static void WINAPI pass_end(IXAudio2VoiceCallback *self) { (void)self; }
static void WINAPI stream_end(IXAudio2VoiceCallback *self) { (void)self; ++streams; }
static void WINAPI buffer_start(IXAudio2VoiceCallback *self, void *context) {
    (void)self;
    XAUDIO2_VOICE_STATE state;
    IXAudio2SourceVoice_GetState(source, &state, 0);
    if ((uintptr_t)context != tag + starts || state.pCurrentBufferContext != context ||
        state.BuffersQueued != 2 - starts) failed = 2;
    ++starts;
}
static void WINAPI buffer_end(IXAudio2VoiceCallback *self, void *context) {
    (void)self;
    if ((uintptr_t)context != tag + ends) failed = 3;
    ++ends;
}
static void WINAPI loop_end(IXAudio2VoiceCallback *self, void *context) {
    (void)self;
    if ((uintptr_t)context != tag) failed = 4;
    ++loops;
}
static void WINAPI voice_error(IXAudio2VoiceCallback *self, void *context, HRESULT hr) {
    (void)self; (void)context; (void)hr;
    failed = 5;
}
static IXAudio2VoiceCallbackVtbl calls = {
    pass_start, pass_end, stream_end, buffer_start, buffer_end, loop_end, voice_error
};
static IXAudio2VoiceCallback callback = {&calls};

#ifdef BLACK_XAUDIO_RENDER
// A voice that starts empty and only gets data when it asks for it.
static IXAudio2SourceVoice *puller;
static volatile unsigned passes, asked, given;
static DWORD starter;
static CRITICAL_SECTION lock;
static CONDITION_VARIABLE turn;
static short silence[4096];
static void WINAPI pull_start(IXAudio2VoiceCallback *self, UINT32 needed) {
    (void)self;
    // Not on the thread that owns the voice: it may hold what this one needs.
    if (GetCurrentThreadId() == starter) { failed = 8; return; }
    EnterCriticalSection(&lock);
    ++passes;
    SleepConditionVariableCS(&turn, &lock, 1);
    LeaveCriticalSection(&lock);
    if (!needed) return;
    ++asked;
    if (needed > sizeof(silence)) { failed = 6; return; }
    XAUDIO2_BUFFER buf = {.AudioBytes = needed, .pAudioData = (BYTE *)silence};
    if (IXAudio2SourceVoice_SubmitSourceBuffer(puller, &buf, NULL)) failed = 7;
}
static void WINAPI pull_nothing(IXAudio2VoiceCallback *self) { (void)self; }
static void WINAPI pull_start_buffer(IXAudio2VoiceCallback *self, void *context) { (void)self; (void)context; }
static void WINAPI pull_end(IXAudio2VoiceCallback *self, void *context) { (void)self; (void)context; ++given; }
static IXAudio2VoiceCallbackVtbl pulls = {
    pull_start, pull_nothing, pull_nothing, pull_start_buffer, pull_end, pull_start_buffer, voice_error
};
static IXAudio2VoiceCallback pull = {&pulls};
#endif

uint64_t entry(void) {
    IXAudio2 *engine;
    IXAudio2MasteringVoice *master;
    IXAudio2SubmixVoice *bus;
    IXAudio2 *other;
    HMODULE dll = LoadLibraryA("xaudio2_8.dll");
    union {
        FARPROC raw;
        HRESULT (WINAPI *create)(IXAudio2 **, UINT32, XAUDIO2_PROCESSOR, DWORD);
    } old;
    CHECK(dll && GetProcAddress(dll, "XAudio2Create") && GetProcAddress(dll, MAKEINTRESOURCEA(1)));
    CHECK(!GetProcAddress(dll, "MissingXAudioFunction"));
    old.raw = GetProcAddress(dll, "XAudio2CreateWithVersionInfo");
    CHECK(old.raw && !old.create(&other, 0, XAUDIO2_DEFAULT_PROCESSOR, 0));
    CHECK(IXAudio2_AddRef(other) == 2 && IXAudio2_Release(other) == 1 && !IXAudio2_Release(other));
    CHECK(FreeLibrary(dll));
    CHECK(!XAudio2Create(&engine, 0, XAUDIO2_DEFAULT_PROCESSOR));
    IXAudio2_StopEngine(engine);
    CHECK(!IXAudio2_CreateMasteringVoice(engine, &master, 2, 48000, 0, NULL, NULL, AudioCategory_GameEffects));
    DWORD mask = 0;
    CHECK(!IXAudio2MasteringVoice_GetChannelMask(master, &mask) && mask == 3);
    CHECK(!IXAudio2_CreateSubmixVoice(engine, &bus, 2, 48000, 0, 0, NULL, NULL));
    XAUDIO2_SEND_DESCRIPTOR send = {0, (IXAudio2Voice *)bus};
    XAUDIO2_VOICE_SENDS sends = {1, &send};
    WAVEFORMATEX fmt = {WAVE_FORMAT_PCM, 1, 48000, 96000, 2, 16, 0};
    CHECK(!IXAudio2_CreateSourceVoice(engine, &source, &fmt, 0, 2.f, &callback, &sends, NULL));
    XAUDIO2_VOICE_DETAILS details;
    IXAudio2SourceVoice_GetVoiceDetails(source, &details);
    CHECK(details.InputChannels == 1 && details.InputSampleRate == 48000);
    float coeffs[2] = {0.5f, -0.25f}, matrix[2] = {0};
    CHECK(!IXAudio2SourceVoice_SetOutputMatrix(source, (IXAudio2Voice *)bus, 1, 2, coeffs, 0));
    IXAudio2SourceVoice_GetOutputMatrix(source, NULL, 1, 2, matrix);
    CHECK(matrix[0] == coeffs[0] && matrix[1] == coeffs[1]);
    CHECK(!IXAudio2SourceVoice_SetFrequencyRatio(source, 0.5f, 0));
    float value = 0;
    IXAudio2SourceVoice_GetFrequencyRatio(source, &value);
    CHECK(value == 0.5f);
    CHECK(!IXAudio2SourceVoice_SetVolume(source, 0.25f, 7));
    IXAudio2SourceVoice_GetVolume(source, &value);
    CHECK(value == 1.f);
    XAUDIO2_BUFFER buf = {
        .AudioBytes = sizeof(samples), .pAudioData = (BYTE *)samples,
        .PlayBegin = 1, .PlayLength = 3, .LoopBegin = 0, .LoopLength = 5, .LoopCount = 1,
        .pContext = (void *)tag
    };
    CHECK(IXAudio2SourceVoice_SubmitSourceBuffer(source, &buf, NULL) == XAUDIO2_E_INVALID_CALL);
    buf.LoopLength = 3;
    CHECK(!IXAudio2SourceVoice_SubmitSourceBuffer(source, &buf, NULL));
    buf.pContext = (void *)(tag + 1);
    buf.LoopLength = buf.LoopCount = 0;
    buf.Flags = XAUDIO2_END_OF_STREAM;
    CHECK(!IXAudio2SourceVoice_SubmitSourceBuffer(source, &buf, NULL));
    CHECK(!IXAudio2SourceVoice_Start(source, 0, 7));
    CHECK(!IXAudio2_CommitChanges(engine, 7));
    IXAudio2SourceVoice_GetVolume(source, &value);
    CHECK(value == 0.25f);
    XAUDIO2_VOICE_STATE state;
    IXAudio2SourceVoice_GetState(source, &state, 0);
    CHECK(state.BuffersQueued == 2 && !state.SamplesPlayed);
    XAUDIO2_PERFORMANCE_DATA stats;
    IXAudio2_GetPerformanceData(engine, &stats);
    CHECK(stats.TotalSourceVoiceCount == 1 && stats.ActiveSubmixVoiceCount == 1);
#ifdef BLACK_XAUDIO_RENDER
    CHECK(!IXAudio2_StartEngine(engine));
    ULONGLONG deadline = GetTickCount64() + 2000;
    while (!streams) CHECK(GetTickCount64() < deadline);
    CHECK(starts == 2 && loops == 1 && streams == 1);
    starter = GetCurrentThreadId();
    InitializeCriticalSection(&lock);
    InitializeConditionVariable(&turn);
    CHECK(!IXAudio2_CreateSourceVoice(engine, &puller, &fmt, 0, 2.f, &pull, NULL, NULL));
    CHECK(!IXAudio2SourceVoice_Start(puller, 0, 0));
    deadline = GetTickCount64() + 2000;
    while (given < 20) {
        CHECK(GetTickCount64() < deadline && !failed);
        EnterCriticalSection(&lock);
        unsigned before = passes;
        Sleep(3);
        CHECK(before == passes);
        LeaveCriticalSection(&lock);
        WakeConditionVariable(&turn);
        Sleep(1); // The lock is not fair: leave it free for the callback.
    }
    CHECK(asked >= given && passes >= asked);
    IXAudio2SourceVoice_DestroyVoice(puller);
#else
    CHECK(!IXAudio2SourceVoice_Stop(source, 0, 0));
    CHECK(!IXAudio2SourceVoice_FlushSourceBuffers(source));
    // The thread of the engine calls back, so this one has to wait for it.
    for (ULONGLONG deadline = GetTickCount64() + 2000; ends < 2; Sleep(1)) CHECK(GetTickCount64() < deadline);
    CHECK(!starts && !loops && !streams);
#endif
    IXAudio2SourceVoice_GetState(source, &state, 0);
    CHECK(ends == 2 && !failed && !state.BuffersQueued && !state.SamplesPlayed && !state.pCurrentBufferContext);
    IXAudio2SourceVoice_DestroyVoice(source);
    IXAudio2SubmixVoice_DestroyVoice(bus);
    IXAudio2MasteringVoice_DestroyVoice(master);
    CHECK(!IXAudio2_Release(engine));
#ifdef BLACK_XAUDIO_RENDER
    return 0x58413252;
#else
    return 0x58413239;
#endif
}
