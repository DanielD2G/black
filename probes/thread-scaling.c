#include <stdint.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#include <pthread.h>
#include <stdio.h>
#include <time.h>
#endif

#ifdef BLACK_SCALE_EIGHT
enum { STREAMS = 256, ROUNDS = 1 << 19 };
_Static_assert(WORKERS >= 1 && WORKERS <= 8, "invalid worker count");
#else
enum { STREAMS = 4, ROUNDS = 1 << 22 };
_Static_assert(WORKERS == 1 || WORKERS == 2 || WORKERS == 4, "invalid worker count");
#endif
static uint32_t results[STREAMS];
#ifdef BLACK_SCALE_BALANCE
static unsigned next_stream;
#endif

#ifdef BLACK_SCALE_EIGHT
static __attribute__((noinline)) void stream(unsigned i) {
    uint32_t x = 0x9e3779b9u * (i + 1);
    for (unsigned j = 0; j < ROUNDS; ++j) {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
    }
    results[i] = x;
}
#endif

static void calculate(unsigned worker) {
#ifdef BLACK_SCALE_BALANCE
    (void)worker;
    for (;;) {
        unsigned i = __atomic_fetch_add(&next_stream, 1, __ATOMIC_RELAXED);
        if (i >= STREAMS) break;
#else
    for (unsigned i = worker; i < STREAMS; i += WORKERS) {
#endif
#ifdef BLACK_SCALE_EIGHT
        stream(i);
#else
        uint32_t x = 0x9e3779b9u * (i + 1);
        for (unsigned j = 0; j < ROUNDS; ++j) {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
        }
        results[i] = x;
#endif
    }
}

static uint32_t checksum(void) {
    uint32_t result = 0;
    for (unsigned i = 0; i < STREAMS; ++i)
        result = result * 16777619u ^ results[i];
    return result;
}

#if defined(BLACK_SERIAL)
uint64_t entry(void) {
    calculate(0);
    return checksum();
}
#elif defined(_WIN32)
static DWORD WINAPI run(void *p) {
    calculate((unsigned)(uintptr_t)p);
    return 0;
}

uint64_t entry(void) {
    HANDLE jobs[WORKERS];
#ifdef BLACK_SCALE_EIGHT
    LARGE_INTEGER hz, begin, end;
    if (!QueryPerformanceFrequency(&hz) || hz.QuadPart != 1000000000 ||
        !QueryPerformanceCounter(&begin)) return 4;
#endif
    for (unsigned i = 0; i < WORKERS; ++i) {
        jobs[i] = CreateThread(NULL, 0, run, (void *)(uintptr_t)i, 0, NULL);
        if (!jobs[i]) return 1;
    }
    for (unsigned i = 0; i < WORKERS; ++i) {
        if (WaitForSingleObject(jobs[i], INFINITE) != WAIT_OBJECT_0) return 2;
        if (!CloseHandle(jobs[i])) return 3;
    }
#ifdef BLACK_SCALE_EIGHT
    if (!QueryPerformanceCounter(&end) || end.QuadPart <= begin.QuadPart) return 5;
    uint64_t ns = (uint64_t)(end.QuadPart - begin.QuadPart);
    char buf[] = "worker_ns 0000000000000000";
    for (unsigned i = 0; i < 16; ++i)
        buf[10 + i] = "0123456789abcdef"[(ns >> (60 - 4 * i)) & 15];
    OutputDebugStringA(buf);
#endif
    return checksum();
}
#else
static void *run(void *p) {
    calculate((unsigned)(uintptr_t)p);
    return NULL;
}

int main(void) {
    pthread_t jobs[WORKERS];
    struct timespec a, b;
    if (clock_gettime(CLOCK_MONOTONIC, &a)) return 1;
    for (unsigned i = 0; i < WORKERS; ++i)
        if (pthread_create(&jobs[i], NULL, run, (void *)(uintptr_t)i)) return 2;
    for (unsigned i = 0; i < WORKERS; ++i)
        if (pthread_join(jobs[i], NULL)) return 3;
    if (clock_gettime(CLOCK_MONOTONIC, &b)) return 4;
    long long ns = (b.tv_sec - a.tv_sec) * 1000000000LL + b.tv_nsec - a.tv_nsec;
    printf("elapsed_us=%lld\nreturned 0x%x\n", ns / 1000, checksum());
    return 0;
}
#endif
