#pragma once
#include <android/log.h>
#include <time.h>

static _Thread_local int buffered;

void black_gpu_buffered(int enabled) { buffered = enabled; }

static int64_t now_ns(void) {
    struct timespec time;
    clock_gettime(CLOCK_MONOTONIC, &time);
    return time.tv_sec * INT64_C(1000000000) + time.tv_nsec;
}

static int chain_images(Gpu *g, uint32_t width, uint32_t height, int d3d12) {
    for (uint32_t i = 0; i < g->target_count; ++i) {
        g->current = &g->targets[i];
        CHECK(black_gpu_target(g, width, height));
        CHECK(black_present_register(g->presenter, i, g->current->frame));
    }
    // Only the D3D12 final-copy exchange can trade an offscreen surface
    // for a display image. The ordinary scanout queue is identical.
    if (d3d12 && g->local_gpu && !g->upscale && exchange_enabled12()) {
        Target *spare = g->current = &g->exchange.spare;
        CHECK(black_gpu_target(g, width, height));
        CHECK(black_present_register(g->presenter, spare->slot, spare->frame));
    }
    g->current = g->targets;
    return VK_SUCCESS;
}

static int create_chain(Gpu *g, uint32_t width, uint32_t height, uint32_t count, int d3d12) {
    if (!g->display)
        return offscreen_chain(g, width, height, count);
    if (count < 2 || count > BLACK_FRAMES || g->presenter || g->current->image)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->sync_fd) {
        g->import_fd = (PFN_vkImportSemaphoreFdKHR)vkGetDeviceProcAddr(g->device, "vkImportSemaphoreFdKHR");
        if (!g->import_fd)
            return VK_ERROR_EXTENSION_NOT_PRESENT;
    }
    g->presenter = g->local_gpu ? black_present_open_local() : black_present_open(getuid());
    if (!g->presenter)
        return VK_ERROR_INITIALIZATION_FAILED;
    // Independent of the logical DXGI backbuffer count. When the panel scans the
    // buffer out directly it stays busy until the next one replaces it, so count
    // one on screen, two on their way to it, one on the GPU and one to record.
    // Three stall the game at 110 or 82.5 of 165 Hz. With four, the GPU still
    // idled about 0.9 ms a frame waiting for the compositor to return one.
    if (g->local_gpu) {
        const char *trace = getenv("BLACK_PRESENT_STATS");
        if (trace && !strcmp(trace, "1"))
            g->latency = calloc(1, sizeof(*g->latency));
        const char *pacing = getenv("BLACK_PACING");
        g->immediate = pacing && !strcmp(pacing, "0");
        const char *slots = getenv("BLACK_FRAME_SLOTS");
        count = slots && *slots >= '3' && *slots <= '0' + BLACK_FRAMES && !slots[1] ? (uint32_t)(*slots - '0') : BLACK_FRAMES;
    }
    g->target_count = count;
    g->previous = -1;
    g->waiting = -1;
    g->buffered = g->local_gpu || (buffered && count == 3);
    CHECK(chain_images(g, width, height, d3d12));
    if (g->local_gpu && !g->sync_fd && !g->get_fence_fd) {
        g->publisher = start_publisher(g->presenter, g->device, g->ready);
        if (!g->publisher)
            return VK_ERROR_INITIALIZATION_FAILED;
    }
    fprintf(stderr, "Vulkan display sync=%s\n", g->sync_fd ? "semaphore_fd" :
            g->get_fence_fd ? "fence_fd" : g->publisher ? "worker" : "apk_wait");
    return VK_SUCCESS;
}

static int chain11(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    return create_chain(g, width, height, count, 0);
}

static int chain12(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    return create_chain(g, width, height, count, 1);
}

static int feedback(Gpu *g, int slot, BlackPad *pad, int *connected) {
    if (g->local_gpu && g->latency)
        CHECK(finish_send12(g->driver12, &g->forward12));
    else if (g->local_gpu)
        CHECK(finish_through12(g->driver12, &g->forward12, g->sent12[slot]));
    BlackFrame frame;
    int64_t started = now_ns();
    CHECK(black_present_wait(g->presenter, &frame, 5000));
    int64_t received = now_ns();
    g->timing.feedback += received - started;
    // A released image is still in the slot that presented it, whatever its number.
    Target *released = NULL;
    for (uint32_t i = 0; i < g->target_count && frame.released >= 0; ++i)
        if (g->targets[i].slot == frame.released)
            released = &g->targets[i];
    if (frame.shown != slot || frame.released != g->previous ||
        (frame.released >= 0 && (!released || released->release_fd >= 0))) {
        if (frame.release_fd >= 0)
            close(frame.release_fd);
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    if (released)
        released->release_fd = frame.release_fd;
    g->previous = slot;
    if (g->local_gpu) {
        if (g->timing.end) g->timing.end += received - started;
        --g->pending_frames;
        if (g->latency)
            sample_feedback(g->latency, frame.present_ns, received, received - started);
        if (frame.present_ns == -1 && g->dropped != UINT64_MAX)
            ++g->dropped;
        else if (frame.present_ns < -1)
            g->dropped = UINT64_MAX;
        else if (frame.present_ns > 0 &&
                 g->presented_count < sizeof(g->presented_ns) / sizeof(*g->presented_ns))
            g->presented_ns[g->presented_count++] = frame.present_ns;
    } else {
        *pad = frame.pad;
        *connected = frame.connected;
    }
    if (!g->timing.frames++)
        g->timing.first = received;
    g->timing.last = received;
    return VK_SUCCESS;
}

int black_gpu_present_stats(Gpu *g, uint64_t *ns, uint32_t capacity, uint64_t *dropped) {
    if (!g || !g->local_gpu || !ns || !dropped || capacity < g->presented_count)
        return -1;
    unsigned count = g->presented_count;
    memcpy(ns, g->presented_ns, count * sizeof(*ns));
    *dropped = g->dropped;
    g->presented_count = 0;
    g->dropped = 0;
    return !count && *dropped == UINT64_MAX ? -1 : (int)count;
}

static int next_feedback(Gpu *g) {
    const unsigned size = sizeof(g->shown);
    if (!g->shown_count)
        return VK_ERROR_INITIALIZATION_FAILED;
    --g->shown_count;
    return feedback(g, g->shown[g->shown_first++ % size], NULL, NULL);
}

// Only the first use of a recycled image needs its release fence. The first
// completion does not release anything, so the first wrap takes two replies.
static int acquire_frame(Gpu *g) {
    if (!g->local_gpu)
        return VK_SUCCESS;
    while (g->pending_frames + (g->previous >= 0) >= (int)g->target_count)
        CHECK(next_feedback(g));
    return VK_SUCCESS;
}

// The last frame stays on screen until the first one of the new size.
static int resize_chain(Gpu *g, uint32_t width, uint32_t height, uint32_t count, int d3d12) {
    if (!g->display)
        return offscreen_resize(g, width, height, count);
    if (!black_present_resizable(g->presenter))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (g->recording)
        CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    while (g->pending_frames)
        CHECK(next_feedback(g));
    CHECK(drop_targets(g));
    CHECK(black_present_resize(g->presenter));
    g->previous = -1;
    return chain_images(g, width, height, d3d12);
}

static int resize11(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    return resize_chain(g, width, height, count, 0);
}

static int resize12(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    return resize_chain(g, width, height, count, 1);
}

static int submit_frame(Gpu *g, int *acquire, int forward) {
    if (!g->presenter)
        return VK_ERROR_INITIALIZATION_FAILED;
    int64_t start = now_ns();
    if (g->timing.end)
        g->timing.record += start - g->timing.end;
    g->timing.end = 0;
    AHardwareBuffer *buffer;
    CHECK(export_frame(g, &buffer, acquire, forward));
    g->timing.submit += now_ns() - start;
    return VK_SUCCESS;
}

static int publish(Gpu *g, int acquire, BlackPad *pad, int *connected) {
    if (!g->display)
        return offscreen_advance(g, acquire, pad, connected);
    // Direct sends must not overtake a queued one. Latency tracking also
    // reads samples that the driver fills. Ordinary forwarded frames only
    // publish another FIFO entry and never read the previous acquire fd.
    if (!g->forward12.queued || g->latency)
        CHECK(finish_send12(g->driver12, &g->forward12));
    int slot = g->current->slot;
    int64_t submitted = now_ns();
    // DXGI interval/tearing policy is applied by SurfaceControl. Present never
    // waits for feedback, even with vsync. Back pressure belongs to image reuse.
    // Preserve guest DXGI validation and report its actual policy. Only the
    // compositor request is overridden (no desired time or back pressure).
    unsigned interval = g->immediate ? 0 : g->sync_interval;
    uint32_t flags = g->immediate ? 0x200u : g->present_flags;
    int rc;
    int forward = g->forward12.queued;
    if (forward) {
        LatencySample *sample = g->latency ? sample_submit(g->latency, submitted, -1, g->sync_interval,
                                                          g->present_flags, g->immediate) : NULL;
        rc = forward_send12(g->driver12, &g->forward12, g->presenter, slot, interval, flags, sample);
    } else if (g->publisher && g->pending) {
        // The worker waits for the fence of the frame.
        settle_driver12(g->driver12, DRAIN_EXPORT12);
        CHECK(driver_error12(g->driver12));
        rc = defer_publish(g->publisher, slot, interval, flags);
        g->deferred = !rc;
    } else if (g->local_gpu) {
        rc = black_present_submit_policy(g->presenter, slot, acquire, interval, flags);
    } else {
        rc = black_present_submit(g->presenter, slot, acquire);
    }
    if (rc)
        return rc;
    g->timing.send += now_ns() - submitted;
    if (g->local_gpu) {
        if (g->latency && !forward)
            sample_submit(g->latency, submitted, acquire, g->sync_interval, g->present_flags, g->immediate);
        g->sent12[slot] = forward ? g->forward12.sent : 0;
        g->shown[(g->shown_first + g->shown_count++) % sizeof(g->shown)] = (uint8_t)slot;
        ++g->pending_frames;
        *connected = black_present_input(g->presenter, pad);
    } else {
        // With three buffers the previous acknowledgement releases the next slot.
        int wait = g->buffered ? g->waiting : slot;
        if (wait >= 0)
            CHECK(feedback(g, wait, pad, connected));
        g->waiting = g->buffered ? slot : -1;
    }
    advance_frame(g, submitted);
    g->timing.end = now_ns();
    return VK_SUCCESS;
}

static int flip(Gpu *g, BlackPad *pad, int *connected) {
    if (!g->display)
        return offscreen_flip11(g, pad, connected);
    // A guest Map(READ) can retire all recorded work before Present.
    // Export starts a fresh buffer for filtering and queue ownership.
    if (!g->recording && !g->local_gpu)
        return VK_ERROR_INITIALIZATION_FAILED;
    int acquire = -1;
    CHECK(submit_frame(g, &acquire, 0));
    int rc = publish(g, acquire, pad, connected);
    if (acquire >= 0)
        close(acquire);
    if (rc)
        return rc;
    int64_t gpu = now_ns();
    CHECK(finish_frame11(g));
    g->timing.end = now_ns();
    g->timing.gpu += g->timing.end - gpu;
    return VK_SUCCESS;
}

static void report12(Gpu *g) {
    unsigned n = g->sample12.submitted - g->sample12.previous;
    if (!n)
        return;
    __android_log_print(ANDROID_LOG_INFO, "BlackLab",
        "swap12 count=%u n=%u buffered=%d submit_us=%lld send_us=%lld feedback_us=%lld complete_us=%lld",
        g->sample12.submitted, n, g->buffered,
        (long long)((g->timing.submit - g->sample12.submit) / 1000),
        (long long)((g->timing.send - g->sample12.send) / 1000),
        (long long)((g->timing.feedback - g->sample12.feedback) / 1000),
        (long long)((g->timing.gpu - g->sample12.gpu) / 1000));
    g->sample12.previous = g->sample12.submitted;
    g->sample12.submit = g->timing.submit;
    g->sample12.send = g->timing.send;
    g->sample12.feedback = g->timing.feedback;
    g->sample12.gpu = g->timing.gpu;
}

static int submit12(Gpu *g, int *acquire) {
    if (!g->display)
        return offscreen_submit(g, acquire);
    // WAIT can precede or follow PUBLISH. Both have finished before the next submission.
    if (g->sample12.submitted - g->sample12.previous == 64)
        report12(g);
    CHECK(submit_frame(g, acquire, 1));
    ++g->sample12.submitted;
    return VK_SUCCESS;
}

static int drain(Gpu *g, double *rate, int *queued) {
    if (!g->display)
        return offscreen_drain(g, rate, queued);
    report12(g);
    CHECK(black_gpu_complete(g, 1));
    while (g->local_gpu && g->pending_frames)
        CHECK(next_feedback(g));
    if (g->waiting >= 0) {
        BlackPad pad;
        int connected;
        CHECK(feedback(g, g->waiting, &pad, &connected));
        g->waiting = -1;
    }
    int n = g->timing.frames;
    if (!n)
        return VK_ERROR_INITIALIZATION_FAILED;
    int64_t span = g->timing.last - g->timing.first;
    *rate = span > 0 ? (n - 1) * 1e9 / span : 0;
    *queued = g->buffered;
    double us = 1.0 / (1000.0 * n);
    __android_log_print(ANDROID_LOG_INFO, "BlackSwap",
        "mode=%c frames=%d %s=%.2f record_us=%.1f submit_us=%.1f send_us=%.1f feedback_us=%.1f gpu_wait_us=%.1f",
        g->buffered ? 'B' : 'A', n, g->local_gpu ? "feedback_fps" : "fps", *rate, g->timing.record * us, g->timing.submit * us,
        g->timing.send * us, g->timing.feedback * us, g->timing.gpu * us);
    return VK_SUCCESS;
}

static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*flip)(Gpu *, BlackPad *, int *);
    int (*drain)(Gpu *, double *, int *);
    int (*resize)(Gpu *, uint32_t, uint32_t, uint32_t);
} swap_ops = {chain11, flip, drain, resize11};

const void *const black_swap = &swap_ops;

static int wait12(Gpu *g) {
    if (!g->display)
        return offscreen_wait(g);
    int64_t started = now_ns();
    int rc = black_gpu_complete(g, 1);
    int64_t elapsed = now_ns() - started;
    g->timing.gpu += elapsed;
    if (g->timing.end)
        g->timing.end += elapsed;
    return rc;
}

// D3D12 submits on ExecuteCommandLists, then lends Present the exported sync FD.
static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*submit)(Gpu *, int *);
    int (*publish)(Gpu *, int, BlackPad *, int *);
    int (*wait)(Gpu *);
    int (*drain)(Gpu *, double *, int *);
    int (*resize)(Gpu *, uint32_t, uint32_t, uint32_t);
} swap12_ops = {chain12, submit12, publish, wait12, drain, resize12};

const void *const black_swap12 = &swap12_ops;
