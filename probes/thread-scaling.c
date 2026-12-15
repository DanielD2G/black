#include <stdint.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#include <pthread.h>
#include <stdio.h>
#include <time.h>
#endif

enum { STREAMS = 4, ROUNDS = 1 << 22 };
_Static_assert(WORKERS == 1 || WORKERS == 2 || WORKERS == 4, "invalid worker count");
static uint32_t results[STREAMS];

static void calculate(unsigned worker) {
    for (unsigned i = worker; i < STREAMS; i += WORKERS) {
        uint32_t x = 0x9e3779b9u * (i + 1);
        for (unsigned j = 0; j < ROUNDS; ++j) {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
        }
        results[i] = x;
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
    for (unsigned i = 0; i < WORKERS; ++i) {
        jobs[i] = CreateThread(NULL, 0, run, (void *)(uintptr_t)i, 0, NULL);
        if (!jobs[i]) return 1;
    }
    for (unsigned i = 0; i < WORKERS; ++i) {
        if (WaitForSingleObject(jobs[i], INFINITE) != WAIT_OBJECT_0) return 2;
        if (!CloseHandle(jobs[i])) return 3;
    }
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
