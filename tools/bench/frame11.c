// Eleven persistent guest threads: producer, renderer, six stealing workers,
// two voice banks and a WASAPI mixer. No game binaries or middleware.
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <malloc.h>
#include <math.h>
#include <stdint.h>

enum { workers = 6, batch = 8, samples = 96, timeout = 10000 };
#ifdef BLACK_FRAME_MIX
// Nine wakes per wave. Alternate one and two audio packets per Present.
enum { waves = 79, scales = 45, packets = 2, producer_blocks = 178 };
static unsigned packet_count(unsigned frame) { return 1 + (frame & 1); }
#else
enum { waves = 184, scales = 126, packets = 7, producer_blocks = 458 };
static unsigned packet_count(unsigned frame) { (void)frame; return packets; }
#endif
static HANDLE ready, draw, joined, presented, audio_start[2], mixed[2], audio_done, shutdown_audio;
static CRITICAL_SECTION jobs, mixer;
static CONDITION_VARIABLE work, drained;
static unsigned epoch, remaining, queued[workers], parent[workers], output[batch], stopping;
static unsigned sleeps[workers], steals[workers], completed[workers];
static unsigned digest[BLACK_FRAMES], pcm_sum[BLACK_FRAMES];
extern uint64_t entry(void); // probes/textured12.c

#ifdef BLACK_FRAME_MIX
#include "frame11_mix.h"
#endif

static void wait(HANDLE event) {
    if (WaitForSingleObject(event, timeout)) ExitProcess(31);
}
static void post(HANDLE semaphore) {
    if (!ReleaseSemaphore(semaphore, 1, NULL)) ExitProcess(32);
}
static void signal_event(HANDLE event) {
    if (!SetEvent(event)) ExitProcess(33);
}

static DWORD WINAPI worker(void *arg) {
    unsigned id = (uintptr_t)arg;
    EnterCriticalSection(&jobs);
    post(ready);
    for (;;) {
        if (stopping) break;
        unsigned lane = id, n = 0;
        while (n < workers && !queued[lane]) {
            lane = (lane + 1) % workers;
            ++n;
        }
        if (n == workers) {
            ++sleeps[id];
            if (!SleepConditionVariableCS(&work, &jobs, timeout)) ExitProcess(34);
            continue;
        }
        // Prefer the local queue, then steal from the next nonempty lane.
        unsigned index = --queued[lane] * workers + lane;
        unsigned source = epoch % workers;
        unsigned next = (source + 1) % workers;
        unsigned seed = epoch * 31 + index + parent[lane];
        LeaveCriticalSection(&jobs);
        steals[id] += lane != id;
        ++completed[id];
        unsigned value = seed;
        for (unsigned j = 0; j < 32; ++j) value = value * 1664525u + 1013904223u;
        if (index & 1) {
            float angle = (seed & 255) * 0.01f;
            float x = cosf(angle), y = sinf(angle);
            if (!(x*x + y*y > 0.999f && x*x + y*y < 1.001f)) ExitProcess(35);
        }
        EnterCriticalSection(&jobs);
        // Two roots publish dependent jobs to initially empty lanes. Each
        // wave has six producer wakes, two child wakes and one completion.
        if (index == source || index == next) {
            unsigned child = (index + 3) % workers;
            parent[child] = value;
            queued[child] = 1;
            WakeConditionVariable(&work);
        }
        output[--remaining] = value;
        if (!remaining) WakeConditionVariable(&drained);
    }
    LeaveCriticalSection(&jobs);
    return 0;
}

static unsigned simulate(unsigned frame) {
    unsigned sum = 0;
    for (unsigned wave = 0; wave < waves; ++wave) {
        EnterCriticalSection(&jobs);
        epoch = frame * waves + wave;
        remaining = batch;
        for (unsigned i = 0; i < 3; ++i) {
            unsigned lane = (epoch + i) % workers;
            parent[lane] = 0;
            queued[lane] = 3 - i;
        }
        LeaveCriticalSection(&jobs);
        unsigned wakes = workers;
#ifdef BLACK_FRAME_MIX
        if (wave < 2) {
            float angle = (frame + wave) * 0.1f;
            float x = mix_cos(angle), y = sinf(angle);
            if (!(x*x + y*y > 0.999f && x*x + y*y < 1.001f)) ExitProcess(57);
            mix_wake(&work);
            --wakes;
        }
#endif
        for (unsigned i = 0; i < wakes; ++i) WakeConditionVariable(&work);
        if (wave < scales) {
            int shift = (int)(wave & 7) - 3;
            double scaled = ldexp((double)(wave + 1), shift);
            if (scaled * 8 != (double)((wave + 1) << (shift + 3))) ExitProcess(36);
            sum += (unsigned)(scaled * 8);
        }
        EnterCriticalSection(&jobs);
        while (remaining)
            if (!SleepConditionVariableCS(&drained, &jobs, timeout)) ExitProcess(37);
        for (unsigned i = 0; i < batch; ++i) sum += output[i];
        LeaveCriticalSection(&jobs);
    }
    return sum;
}

// Retain the whole burst through the frame. Check both ends after concurrent
// use of the same CRT heap, including allocations above the small size classes.
static unsigned *blocks[2][458];
static unsigned burst(unsigned side, unsigned frame, int release) {
    unsigned sum = 0;
    for (unsigned i = 0; i < (side ? 229u : producer_blocks); ++i) {
        unsigned words = 16u << (i % 7), alignment = 16u << (i % 3);
#ifdef BLACK_FRAME_MIX
        // Only a small part of the burst needs page-sized buffers.
        words = 16u << (i % 5);
        if (!side && i < 14) {
            words = i < 2 ? 4096 : 1024;
            alignment = 32;
        }
#endif
        unsigned tag = (side << 24) | (frame << 16) | i;
        unsigned **slot = &blocks[side][i];
        if (!release) {
            *slot = _aligned_malloc(words * sizeof(unsigned), alignment);
            if (!*slot || ((uintptr_t)*slot & (alignment - 1))) ExitProcess(38);
            (*slot)[0] = tag;
            (*slot)[words - 1] = ~tag;
        } else {
            if ((*slot)[0] != tag || (*slot)[words - 1] != ~tag) ExitProcess(39);
            sum += (*slot)[0];
            _aligned_free(*slot);
        }
    }
    return sum;
}

static int banks[2][packets][samples];
static DWORD WINAPI voices(void *arg) {
    unsigned id = (uintptr_t)arg;
    post(ready);
    for (unsigned f = 0; f < BLACK_FRAMES; ++f) {
        wait(audio_start[id]);
        for (unsigned k = 0; k < packet_count(f); ++k) {
            for (unsigned i = 0; i < samples; ++i) {
                int sample = 0;
                for (unsigned v = 1; v <= 16; ++v)
                    sample += (int)(((f * packets + k) * samples + i) * (v + id * 16) & 255) - 128;
                EnterCriticalSection(&mixer);
                banks[id][k][i] = sample;
                LeaveCriticalSection(&mixer);
            }
            post(mixed[id]);
        }
    }
    wait(shutdown_audio);
    return 0;
}

static DWORD WINAPI audio(void *arg) {
    (void)arg;
    IMMDeviceEnumerator *devices;
    IMMDevice *device;
    IAudioClient *client;
    IAudioRenderClient *render;
    WAVEFORMATEX *format;
    if (FAILED(CoInitializeEx(NULL, COINIT_MULTITHREADED)) ||
        FAILED(CoCreateInstance(&CLSID_MMDeviceEnumerator, NULL, CLSCTX_ALL,
                                &IID_IMMDeviceEnumerator, (void **)&devices)) ||
        FAILED(IMMDeviceEnumerator_GetDefaultAudioEndpoint(devices, eRender, eConsole, &device)) ||
        FAILED(IMMDevice_Activate(device, &IID_IAudioClient, CLSCTX_ALL, NULL, (void **)&client)) ||
        FAILED(IAudioClient_GetMixFormat(client, &format)) || format->wBitsPerSample != 32 ||
        FAILED(IAudioClient_Initialize(client, AUDCLNT_SHAREMODE_SHARED, 0, 853333, 0, format, NULL)) ||
        FAILED(IAudioClient_GetService(client, &IID_IAudioRenderClient, (void **)&render))) ExitProcess(40);
    post(ready);
    for (unsigned f = 0; f < BLACK_FRAMES; ++f) {
        unsigned checksum = 0;
        for (unsigned k = 0; k < packet_count(f); ++k) {
            wait(mixed[0]);
            wait(mixed[1]);
            UINT32 padding;
            BYTE *data;
            if (FAILED(IAudioClient_GetCurrentPadding(client, &padding)) || padding != k * samples ||
                FAILED(IAudioRenderClient_GetBuffer(render, samples, &data))) ExitProcess(41);
            for (unsigned i = 0; i < samples; ++i) {
                EnterCriticalSection(&mixer);
                int value = banks[0][k][i] + banks[1][k][i];
                LeaveCriticalSection(&mixer);
                checksum = checksum * 33 + value;
                for (unsigned c = 0; c < format->nChannels; ++c)
                    ((float *)data)[i * format->nChannels + c] = value / 4096.0f;
            }
            if (FAILED(IAudioRenderClient_ReleaseBuffer(render, samples, 0))) ExitProcess(42);
        }
#ifdef BLACK_FRAME_MIX
        UINT queued_samples;
        if (FAILED(IAudioClient_GetCurrentPadding(client, &queued_samples)) ||
            queued_samples != packet_count(f) * samples) ExitProcess(55);
#endif
        // Exercise real stream submissions without playing sound on the host.
        if (FAILED(IAudioClient_Reset(client))) ExitProcess(43);
        pcm_sum[f] = checksum;
        signal_event(audio_done);
    }
    wait(shutdown_audio);
    IAudioRenderClient_Release(render);
    IAudioClient_Release(client);
    IMMDevice_Release(device);
    IMMDeviceEnumerator_Release(devices);
    CoTaskMemFree(format);
    CoUninitialize();
    return 0;
}

static unsigned rendering;
void render_begin(UINT frame) {
    if (!frame) post(ready);
    wait(draw);
    rendering = frame;
#ifdef BLACK_FRAME_MIX
    prepare_materials(frame);
#endif
    burst(1, frame, 0);
}
void render_join(void) {
    wait(joined);
    digest[rendering] += burst(1, rendering, 1);
}
void render_done(void) {
    signal_event(presented);
}
static DWORD WINAPI renderer(void *arg) {
    (void)arg;
    uint64_t result = entry();
    if (result != (0xd1300000u | BLACK_FRAMES)) ExitProcess((UINT)result);
    return 0;
}

static void report(unsigned id, unsigned a, unsigned b, unsigned c) {
    char line[64] = "frame11";
    unsigned values[] = {id, a, b, c};
    for (unsigned i = 0; i < 4; ++i) {
        line[7 + i * 9] = ' ';
        for (unsigned j = 0; j < 8; ++j)
            line[8 + i * 9 + j] = "0123456789abcdef"[(values[i] >> (28 - 4*j)) & 15];
    }
    OutputDebugStringA(line);
}

DWORD frame11(void) {
    InitializeCriticalSection(&jobs);
    InitializeCriticalSection(&mixer);
    InitializeConditionVariable(&work);
    InitializeConditionVariable(&drained);
    ready = CreateSemaphoreW(NULL, 0, 10, NULL);
    draw = CreateEventW(NULL, FALSE, FALSE, NULL);
    joined = CreateEventW(NULL, FALSE, FALSE, NULL);
    presented = CreateEventW(NULL, FALSE, FALSE, NULL);
    audio_done = CreateEventW(NULL, FALSE, FALSE, NULL);
    shutdown_audio = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!ready || !draw || !joined || !presented || !audio_done || !shutdown_audio) return 44;
    HANDLE threads[10];
    threads[0] = CreateThread(NULL, 0, renderer, NULL, 0, NULL);
    for (uintptr_t i = 0; i < workers; ++i)
        threads[1+i] = CreateThread(NULL, 0, worker, (void *)i, 0, NULL);
    for (uintptr_t i = 0; i < 2; ++i) {
        audio_start[i] = CreateEventW(NULL, FALSE, FALSE, NULL);
        mixed[i] = CreateSemaphoreW(NULL, 0, packets, NULL);
        if (!audio_start[i] || !mixed[i]) return 45;
        threads[7+i] = CreateThread(NULL, 0, voices, (void *)i, 0, NULL);
    }
    threads[9] = CreateThread(NULL, 0, audio, NULL, 0, NULL);
    for (unsigned i = 0; i < 10; ++i) {
        if (!threads[i]) return 46;
        wait(ready);
    }
    OutputDebugStringA("frame11 ready");
    for (unsigned f = 0; f < BLACK_FRAMES; ++f) {
        signal_event(draw);
        signal_event(audio_start[0]);
        signal_event(audio_start[1]);
        burst(0, f, 0);
        unsigned sum = simulate(f);
#ifdef BLACK_FRAME_MIX
        poll_inputs(f);
        sum = mix_checksum(f, sum);
#endif
        wait(audio_done);
        digest[f] = sum + pcm_sum[f] + burst(0, f, 1);
        signal_event(joined);
        wait(presented);
    }
    EnterCriticalSection(&jobs);
    stopping = 1;
    WakeAllConditionVariable(&work);
    LeaveCriticalSection(&jobs);
    signal_event(shutdown_audio);
    if (WaitForMultipleObjects(10, threads, TRUE, timeout)) return 47;
    for (unsigned i = 0; i < 10; ++i) {
        DWORD code;
        if (!GetExitCodeThread(threads[i], &code) || code) return 48;
    }
    unsigned hash = 1;
    for (unsigned i = 0; i < BLACK_FRAMES; ++i) hash = hash * 33 + digest[i];
    for (unsigned i = 0; i < workers; ++i) report(i, completed[i], steals[i], sleeps[i]);
    report(workers, hash, BLACK_FRAMES, waves);
    return 0;
}
