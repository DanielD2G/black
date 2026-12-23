// Four measured workers. The entry thread produces events for worker 2 in
// both solo and mixed runs, and otherwise waits for the workers to finish.
#include <stdint.h>
enum { draws = 128, words = 16384, events = 32, samples = 4096 };
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include "record12.h"
typedef HANDLE Event;
typedef HANDLE Thread;
#define WORKER DWORD WINAPI
static HANDLE file;
static Event make_event(void) { return CreateEventW(NULL, FALSE, FALSE, NULL); }
static int post(Event e) { return SetEvent(e); }
static int wait_event(Event e) { return WaitForSingleObject(e, 5000) == WAIT_OBJECT_0; }
static uint64_t now(void) {
    LARGE_INTEGER value;
    QueryPerformanceCounter(&value);
    return value.QuadPart;
}
static void report(unsigned id, uint64_t count, uint64_t begin, uint64_t ns, unsigned hash) {
    char out[80] = "worker ";
    out[7] = '0' + id;
    uint64_t values[] = {count, begin, ns, hash};
    for (unsigned i = 0; i < 4; ++i) {
        out[8 + 17*i] = ' ';
        for (int j = 0; j < 16; ++j)
            out[9 + 17*i + j] = "0123456789abcdef"[(values[i] >> (60 - 4*j)) & 15];
    }
    OutputDebugStringA(out);
}
#else
#include <dispatch/dispatch.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>
typedef dispatch_semaphore_t Event;
typedef pthread_t Thread;
#define WORKER void *
static int file;
static Event make_event(void) { return dispatch_semaphore_create(0); }
static int post(Event e) { dispatch_semaphore_signal(e); return 1; }
static int wait_event(Event e) { return !dispatch_semaphore_wait(e, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)); }
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_MONOTONIC); }
static void report(unsigned id, uint64_t count, uint64_t begin, uint64_t ns, unsigned hash) {
    printf("worker %u %016llx %016llx %016llx %016x\n", id, count, begin, ns, hash);
}
// ARM64 reference stores the same DrawInstanced arguments in an in-memory list.
static volatile struct Draw { unsigned vertices, instances, first, start; } commands[draws];
#endif

static uint32_t data[words];
static int16_t voices[4][samples];
static volatile int16_t pcm[samples];
static Event ready[4], start[4], available, consumed;
static unsigned item, done;
static struct Result { uint64_t count, begin, ns; unsigned hash; } results[4];

static unsigned record_draws(void) {
#ifdef _WIN32
    if (!begin_draw()) return 0;
#endif
    unsigned hash = 1;
    for (unsigned i = 0; i < draws; ++i) {
#ifdef _WIN32
        ID3D12GraphicsCommandList_DrawInstanced(list, 3, 1, i & 1, i);
#else
        commands[i] = (struct Draw){3, 1, i & 1, i};
#endif
        hash = hash * 33 + (i & 1) + i;
    }
#ifdef _WIN32
    if (FAILED(ID3D12GraphicsCommandList_Close(list))) return 0;
#endif
    return hash;
}

static unsigned read_file(void) {
#ifdef _WIN32
    DWORD n;
    if (SetFilePointer(file, 0, NULL, FILE_BEGIN) != 0 ||
        !ReadFile(file, data, sizeof(data), &n, NULL) || n != sizeof(data)) return 0;
#else
    if (lseek(file, 0, SEEK_SET) != 0 || read(file, data, sizeof(data)) != sizeof(data)) return 0;
#endif
    unsigned hash = 1;
    for (unsigned j = 0; j < words; j += 16) hash = hash * 33 ^ data[j];
    return hash;
}

static unsigned receive(void) {
    unsigned hash = 1;
    for (unsigned i = 0; i < events; ++i) {
        if (!wait_event(available) || item != i) return 0;
        hash = hash * 33 + item;
        if (!post(consumed)) return 0;
    }
    return hash;
}

static unsigned mix(void) {
    unsigned hash = 1;
    for (unsigned i = 0; i < samples; ++i) {
        pcm[i] = (voices[0][i] + voices[1][i] + voices[2][i] + voices[3][i]) >> 2;
        hash = hash * 33 ^ (uint16_t)pcm[i];
    }
    return hash;
}

static WORKER run(void *arg) {
    unsigned id = (uintptr_t)arg;
    unsigned (*const jobs[])(void) = {record_draws, read_file, receive, mix};
    if (!post(ready[id]) || !wait_event(start[id])) return 0;
    uint64_t warm = now(), begin = 0, end, count = 0;
    unsigned hash = 0;
    do {
        unsigned value = jobs[id]();
        if (!value || (hash && hash != value)) return 0;
        hash = value;
        end = now();
        if (!begin) {
            if (end - warm >= 25000000) begin = end;
        } else ++count;
    } while (!begin || end - begin < 250000000);
    results[id] = (struct Result){count, begin, end - begin, hash};
    if (id == 2) {
        if (!wait_event(available)) return 0;
        done = 1;
        post(consumed);
    }
    return 0;
}

#ifdef _WIN32
unsigned entry(void) {
    unsigned mask = 0;
    const char *arg = GetCommandLineA();
    while (*arg) mask = *arg++ - '0';
    if (mask == 9) mask = 15;
    if (mask & 1 && !setup_draw()) return 1;
    if (mask & 2) {
        file = CreateFileA("input.bin", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        if (file == INVALID_HANDLE_VALUE) return 2;
    }
#else
int main(int argc, char **argv) {
    if (argc != 2) return 1;
    unsigned mask = argv[1][0] - '0';
    if (mask == 9) mask = 15;
    if (mask & 2 && (file = open("input.bin", O_RDONLY)) < 0) return 2;
#endif
    Thread threads[4];
    available = make_event();
    consumed = make_event();
    for (unsigned i = 0; i < 4; ++i) {
        if (!(mask & (1u << i))) continue;
        if (i == 3) {
            unsigned x = 1;
            for (unsigned j = 0; j < samples; ++j)
                for (unsigned k = 0; k < 4; ++k)
                    voices[k][j] = (x = x * 1664525 + 1013904223) >> 16;
        }
        ready[i] = make_event();
        start[i] = make_event();
#ifdef _WIN32
        threads[i] = CreateThread(NULL, 0, run, (void *)(uintptr_t)i, 0, NULL);
        if (!threads[i]) return 3;
#else
        if (pthread_create(&threads[i], NULL, run, (void *)(uintptr_t)i)) return 3;
#endif
        if (!wait_event(ready[i])) return 4;
    }
#ifdef _WIN32
    OutputDebugStringA("contention ready");
#else
    fprintf(stderr, "contention ready\n");
#endif
    for (unsigned i = 0; i < 4; ++i)
        if ((mask & (1u << i)) && !post(start[i])) return 5;
    if (mask & 4) {
        unsigned i = 0;
        do {
            item = i++ % events;
            if (!post(available) || !wait_event(consumed)) return 6;
        } while (!done);
    }
    for (unsigned i = 0; i < 4; ++i) {
        if (!(mask & (1u << i))) continue;
#ifdef _WIN32
        if (WaitForSingleObject(threads[i], 5000)) return 7;
#else
        if (pthread_join(threads[i], NULL)) return 7;
#endif
        struct Result r = results[i];
        if (!r.count) return 8 + i;
        report(i, r.count, r.begin, r.ns, r.hash);
    }
    return 0;
}
