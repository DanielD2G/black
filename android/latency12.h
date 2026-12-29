#pragma once
#include "present_fences.h"
#include "../native/black_profiler.h"
#include <fcntl.h>
#include <stdio.h>
#include <time.h>

// Match GPU and display sync files in submission order. The receiver may
// need several callbacks before the oldest present fence has signalled.
typedef struct {
    uint64_t frame, thread_ns, submitted, feedback_wait, feedback_at;
    uint32_t interval, flags;
    int fd;
} LatencySample;

enum { LATENCY_CAPACITY = 16 };
typedef struct {
    uint64_t serial, previous_cpu, previous_submit;
    unsigned head, ack, tail, disabled;
    int tid;
    LatencySample samples[LATENCY_CAPACITY];
} PresentLatency;

static void close_latency(PresentLatency *l) {
    while (l->head != l->tail) {
        int fd = l->samples[l->head++ % LATENCY_CAPACITY].fd;
        if (fd >= 0)
            close(fd);
    }
    l->disabled = 1;
}

static LatencySample *sample_submit(PresentLatency *l, uint64_t now, int acquire, uint32_t interval,
                                    uint32_t flags, int immediate) {
    if (l->disabled)
        return NULL;
    if (l->tail - l->head == LATENCY_CAPACITY) {
        close_latency(l);
        fprintf(stderr, "compat latency12 unavailable=overflow\n");
        return NULL;
    }
    struct timespec cpu;
    int tid = gettid();
    uint64_t ns = clock_gettime(CLOCK_THREAD_CPUTIME_ID, &cpu) == 0
                      ? cpu.tv_sec * UINT64_C(1000000000) + cpu.tv_nsec : 0;
    LatencySample *s = &l->samples[l->tail++ % LATENCY_CAPACITY];
    *s = (LatencySample){.frame = ++l->serial, .submitted = now, .interval = interval,
        .flags = flags, .thread_ns = l->tid == tid && ns >= l->previous_cpu && l->previous_cpu
                                    ? ns - l->previous_cpu : 0,
        .fd = acquire < 0 ? -1 : fcntl(acquire, F_DUPFD_CLOEXEC, 0)};
    if (!l->previous_submit)
        fprintf(stderr, "compat latency12 immediate=%d tid=%d\n", immediate, tid);
    l->previous_submit = now;
    l->previous_cpu = ns;
    l->tid = tid;
    return s;
}

static void sample_feedback(PresentLatency *l, int64_t shown, uint64_t received, uint64_t wait) {
    if (l->disabled || l->ack == l->tail)
        return;
    LatencySample *ack = &l->samples[l->ack++ % LATENCY_CAPACITY];
    ack->feedback_at = received;
    ack->feedback_wait = wait;
    if (!shown)
        return;
    // PresentFences clears the entire queue on the ninth pending sample.
    if (shown == -2 && l->ack - l->head > 8) {
        close_latency(l);
        fprintf(stderr, "compat latency12 unavailable=desync\n");
        return;
    }
    LatencySample *s = &l->samples[l->head++ % LATENCY_CAPACITY];
    int64_t ready = s->fd >= 0 ? signal_time(s->fd) : -2;
    if (s->fd >= 0)
        close(s->fd);
    black_profiler_event(50, s->frame, s->submitted, shown > 0 ? shown : 0, ready > 0 ? ready : 0, s->thread_ns);
    fprintf(stderr, "compat latency12 frame=%llu interval=%u flags=%u submit_ns=%llu gpu_ns=%lld "
            "display_ns=%lld feedback_ns=%llu wait_ns=%llu thread_ns=%llu\n",
            (unsigned long long)s->frame, s->interval, s->flags, (unsigned long long)s->submitted,
            (long long)ready, (long long)shown, (unsigned long long)s->feedback_at,
            (unsigned long long)s->feedback_wait, (unsigned long long)s->thread_ns);
}
