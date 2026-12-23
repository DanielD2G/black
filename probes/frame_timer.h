#pragma once
#ifndef FRAMES
#define FRAMES 241
#endif
static uint64_t cpu_time(void) {
    FILETIME created, exited, kernel, user;
    if (!GetProcessTimes(GetCurrentProcess(), &created, &exited, &kernel, &user))
        return 0;
    return ((uint64_t)kernel.dwHighDateTime << 32) + kernel.dwLowDateTime +
           ((uint64_t)user.dwHighDateTime << 32) + user.dwLowDateTime;
}

typedef struct {
    LARGE_INTEGER start, first, frequency;
    uint64_t cpu;
} FrameTimer;

static void begin_probe(FrameTimer *timer) {
    QueryPerformanceFrequency(&timer->frequency);
    QueryPerformanceCounter(&timer->start);
}

static void first_present(FrameTimer *timer) {
    timer->cpu = cpu_time();
    QueryPerformanceCounter(&timer->first);
}

static uint64_t finish_probe(FrameTimer *timer, IDXGISwapChain *chain) {
    LARGE_INTEGER last;
    LARGE_INTEGER first = timer->first, start = timer->start, frequency = timer->frequency;
    uint64_t cpu = timer->cpu;
    QueryPerformanceCounter(&last);
    uint64_t end_cpu = cpu_time();
    UINT count;
    if (FAILED(IDXGISwapChain_GetLastPresentCount(chain, &count)) || count != FRAMES)
        return 7;
    if (FRAMES == 4)
        return 0xd1100000 | count;
    // Return entry-to-first-Present in ms and the subsequent wall and process CPU
    // totals in 100 us ticks. No timers or logging inside the measured loop.
    uint64_t startup = (first.QuadPart - start.QuadPart) * 1000 / frequency.QuadPart;
    uint64_t wall = (last.QuadPart - first.QuadPart) * 10000 / frequency.QuadPart;
    uint64_t ticks = (end_cpu - cpu) / 1000;
    if (!cpu || !ticks || !wall || startup >= 65536 || wall >= (1 << 20) || ticks >= (1 << 20))
        return 8;
    return (0xd1ull << 56) | (startup << 40) | (wall << 20) | ticks;
}
