// The kernels of core.c and spread.c with a second guest thread alive, as in any game.
// Black leaves its single-thread dispatcher as soon as one exists.
#include "spread.c"

#ifndef _WIN32
#include <stdio.h>
#endif

typedef u64 (*Kernel)(void);
static const struct { const char *name; Kernel run; } kernels[] = {
    {"integers", integers}, {"calls", calls}, {"indirect_switch", indirect_switch},
    {"imports", imports}, {"heap", heap}, {"critical", critical}, {"strings", strings},
    {"audio", audio}, {"matrix4", matrix4}, {"sequential", sequential}, {"scattered", scattered},
    {"spread", spread}};
enum { KERNELS = sizeof(kernels) / sizeof(*kernels), REPEATS = 5 };

static u64 now(void) {
#ifdef _WIN32
    LARGE_INTEGER v, f;
    QueryPerformanceFrequency(&f);
    QueryPerformanceCounter(&v);
    return (u64)v.QuadPart / f.QuadPart * 1000000000u + (u64)v.QuadPart % f.QuadPart * 1000000000u / f.QuadPart;
#else
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (u64)t.tv_sec * 1000000000u + t.tv_nsec;
#endif
}

static void report(const char *name, u64 ns, u64 count, u64 hash) {
#ifdef _WIN32
    char line[128], *p = line;
    for (const char *s = "case "; *s; ++s) *p++ = *s;
    while (*name) *p++ = *name++;
    const u64 values[] = {ns, count, hash};
    for (unsigned i = 0; i < 3; ++i) {
        *p++ = ' ';
        for (int shift = 60; shift >= 0; shift -= 4) *p++ = "0123456789abcdef"[values[i] >> shift & 15];
    }
    *p = 0;
    OutputDebugStringA(line);
#else
    printf("case %s %016llx %016llx %016llx\n", name, (unsigned long long)ns,
           (unsigned long long)count, (unsigned long long)hash);
#endif
}

static void measure(void) {
    for (unsigned i = 0; i < KERNELS; ++i) {
        // A fixed count gives a result that both builds must agree on.
        bench_count = 1000;
        u64 hash = kernels[i].run(), count = 1000, best;
        for (;; count *= 2) {
            bench_count = count;
            u64 start = now();
            kernels[i].run();
            best = now() - start;
            if (best >= 20000000 || count > 1u << 30) break;
        }
        for (int n = 0; n < REPEATS; ++n) {
            bench_count = count;
            u64 start = now();
            kernels[i].run();
            u64 elapsed = now() - start;
            if (elapsed < best) best = elapsed;
        }
        report(kernels[i].name, best, count, hash);
    }
}

#ifdef _WIN32
static HANDLE started, never;
static DWORD WINAPI peer(void *unused) {
    (void)unused;
    SetEvent(started);
    return WaitForSingleObject(never, INFINITE);
}
void entry(void) {
    started = CreateEventW(0, 1, 0, 0);
    never = CreateEventW(0, 1, 0, 0);
    CreateThread(0, 0, peer, 0, 0, 0);
    WaitForSingleObject(started, INFINITE);
    measure();
    ExitProcess(0);
}
#else
int main(void) {
    measure();
    return 0;
}
#endif
