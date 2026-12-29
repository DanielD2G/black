#pragma once

// BLACK_LOAD_STATS=1: what the thread that records spends on a frame of Direct3D 12,
// with the thread of driver12.h and without it. A line covers FRAMES_METER12 frames and
// one choice of BLACK_TRIAL12, and the first frames after a change belong to no line.
enum { FRAMES_METER12 = 60, SETTLE_METER12 = 10 };
static const char *const drain_names12[DRAINS12] = {
    [DRAIN_FULL12] = "full", [DRAIN_FENCE12] = "fence", [DRAIN_EXPORT12] = "export", [DRAIN_SEND12] = "send", [DRAIN_QUERY12] = "query",
    [DRAIN_IDLE12] = "idle", [DRAIN_SPARSE12] = "sparse", [DRAIN_WHOLE12] = "whole", [DRAIN_TRIAL12] = "trial",
    [DRAIN_OTHERS12] = "others"};

typedef struct {
    uint64_t wall, cpu, driver_cpu, doze, calls, bytes, sleeps, drains[DRAINS12], drain_ns[DRAINS12];
} Sample12;

typedef struct Meter12 {
    pthread_t thread;
    uint64_t mask, passes;
    unsigned frames; // Since the first one after a change.
    Sample12 start;
} Meter12;

static void play_clock12(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)c;
    (void)from;
    atomic_store_explicit(&d->cpu_ns, driver_clock12(CLOCK_THREAD_CPUTIME_ID), memory_order_relaxed);
}

static Sample12 sample_driver12(Driver12 *d) {
    Sample12 s = {.wall = driver_clock12(CLOCK_MONOTONIC), .cpu = driver_clock12(CLOCK_THREAD_CPUTIME_ID)};
    if (!d)
        return s;
    s.driver_cpu = atomic_load_explicit(&d->cpu_ns, memory_order_relaxed);
    s.doze = atomic_load_explicit(&d->doze_ns, memory_order_relaxed);
    s.calls = atomic_load_explicit(&d->calls, memory_order_relaxed);
    s.bytes = d->write;
    s.sleeps = atomic_load_explicit(&d->sleeps, memory_order_relaxed);
    for (unsigned i = 0; i < DRAINS12; ++i) {
        s.drains[i] = atomic_load_explicit(&d->drains[i], memory_order_relaxed);
        s.drain_ns[i] = atomic_load_explicit(&d->drain_ns[i], memory_order_relaxed);
    }
    return s;
}

static void say_driver12(const Gpu *g, const Meter12 *m, unsigned frames) {
    const Sample12 *a = &m->start, b = sample_driver12(g->driver12);
    const double each = frames, us = 1e3 * frames;
    char drains[512] = "";
    size_t used = 0;
    for (unsigned i = 0; i < DRAINS12; ++i)
        if (b.drains[i] != a->drains[i] && used < sizeof(drains))
            used += (size_t)snprintf(drains + used, sizeof(drains) - used, " %s=%.2f/%.1f", drain_names12[i],
                                     (double)(b.drains[i] - a->drains[i]) / each,
                                     (double)(b.drain_ns[i] - a->drain_ns[i]) / us);
    fprintf(stderr, "compat driver12 frame=%llu n=%u ring=%d off=%#llx wall_us=%.1f record_us=%.1f driver_us=%.1f doze_us=%.1f "
            "calls=%.1f bytes=%.0f sleeps=%.2f passes=%.1f%s\n",
            (unsigned long long)g->frames, frames, g->driver12 && !(m->mask & TRIAL_DRIVER12), (unsigned long long)m->mask,
            (double)(b.wall - a->wall) / us, (double)(b.cpu - a->cpu) / us, (double)(b.driver_cpu - a->driver_cpu) / us,
            (double)(b.doze - a->doze) / us, (double)(b.calls - a->calls) / each, (double)(b.bytes - a->bytes) / each,
            (double)(b.sleeps - a->sleeps) / each, (double)(g->pass_serial12 - m->passes) / each, drains);
}

static void start_meter12(Gpu *g) {
    const char *flag = getenv("BLACK_LOAD_STATS");
    if (flag && !strcmp(flag, "1"))
        g->meter12 = calloc(1, sizeof(*g->meter12));
}

// After every frame, on the thread that presents it. That is the one that records.
static void meter_frame12(Gpu *g) {
    Meter12 *m = g->meter12;
    if (!m)
        return;
    const uint64_t mask = atomic_load_explicit(&trial_mask12, memory_order_relaxed);
    if (m->mask != mask || !m->frames || !pthread_equal(m->thread, pthread_self()))
        *m = (Meter12){.thread = pthread_self(), .mask = mask};
    if (g->driver12)
        atomic_store_explicit(&g->driver12->recorder, (uintptr_t)pthread_self(), memory_order_relaxed);
    if (g->driver12 && !(mask & TRIAL_DRIVER12))
        dictate12(g->driver12, VK_NULL_HANDLE, play_clock12, 0);
    ++m->frames;
    if (m->frames > SETTLE_METER12 && (m->frames - SETTLE_METER12) % FRAMES_METER12 == 0)
        say_driver12(g, m, FRAMES_METER12);
    else if (m->frames != SETTLE_METER12)
        return;
    m->start = sample_driver12(g->driver12);
    m->passes = g->pass_serial12;
}
