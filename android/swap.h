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

static int chain(Gpu *g, uint32_t width, uint32_t height, uint32_t count) {
    if (count < 2 || count > BLACK_SLOTS || count > sizeof(g->targets) / sizeof(Target) ||
        g->presenter || g->current->image)
        return VK_ERROR_INITIALIZATION_FAILED;
    g->import_fd = (PFN_vkImportSemaphoreFdKHR)vkGetDeviceProcAddr(g->device, "vkImportSemaphoreFdKHR");
    if (!g->import_fd)
        return VK_ERROR_EXTENSION_NOT_PRESENT;
    VkSemaphoreCreateInfo sem = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    CHECK(vkCreateSemaphore(g->device, &sem, NULL, &g->imported));
    g->presenter = black_present_open(getuid());
    if (!g->presenter)
        return VK_ERROR_INITIALIZATION_FAILED;
    g->target_count = count;
    g->previous = -1;
    g->waiting = -1;
    g->buffered = buffered && count == 3;
    for (uint32_t i = 0; i < count; ++i) {
        g->current = &g->targets[i];
        CHECK(black_gpu_target(g, width, height));
        CHECK(black_present_register(g->presenter, i, g->current->frame));
    }
    g->current = g->targets;
    return VK_SUCCESS;
}

static int feedback(Gpu *g, int slot, BlackPad *pad, int *connected) {
    BlackFrame frame;
    int64_t started = now_ns();
    CHECK(black_present_wait(g->presenter, &frame, 5000));
    int64_t received = now_ns();
    g->timing.feedback += received - started;
    if (frame.shown != slot || frame.released != g->previous ||
        (frame.released >= 0 && g->targets[frame.released].release_fd >= 0)) {
        if (frame.release_fd >= 0)
            close(frame.release_fd);
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    if (frame.released >= 0)
        g->targets[frame.released].release_fd = frame.release_fd;
    g->previous = slot;
    *pad = frame.pad;
    *connected = frame.connected;
    if (!g->timing.frames++)
        g->timing.first = received;
    g->timing.last = received;
    return VK_SUCCESS;
}

static int submit_frame(Gpu *g, int *acquire) {
    if (!g->presenter)
        return VK_ERROR_INITIALIZATION_FAILED;
    int64_t start = now_ns();
    if (g->timing.end)
        g->timing.record += start - g->timing.end;
    g->timing.end = 0;
    AHardwareBuffer *buffer;
    CHECK(black_gpu_export(g, &buffer, acquire));
    g->timing.submit += now_ns() - start;
    return VK_SUCCESS;
}

static int publish(Gpu *g, int acquire, BlackPad *pad, int *connected) {
    int slot = g->current - g->targets;
    int64_t submitted = now_ns();
    int rc = black_present_submit(g->presenter, slot, acquire);
    if (rc)
        return rc;
    g->timing.send += now_ns() - submitted;
    // With three buffers the previous acknowledgement releases the next slot.
    int wait = g->buffered ? g->waiting : slot;
    if (wait >= 0)
        CHECK(feedback(g, wait, pad, connected));
    g->waiting = g->buffered ? slot : -1;
    g->current = &g->targets[(slot + 1) % g->target_count];
    g->timing.end = now_ns();
    return VK_SUCCESS;
}

static int flip(Gpu *g, BlackPad *pad, int *connected) {
    if (!g->recording)
        return VK_ERROR_INITIALIZATION_FAILED;
    int acquire = -1;
    CHECK(submit_frame(g, &acquire));
    int rc = publish(g, acquire, pad, connected);
    if (acquire >= 0)
        close(acquire);
    if (rc)
        return rc;
    int64_t gpu = now_ns();
    CHECK(black_gpu_complete(g, 1));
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
    // WAIT can precede or follow PUBLISH. Both have finished before the next submission.
    if (g->sample12.submitted - g->sample12.previous == 64)
        report12(g);
    CHECK(submit_frame(g, acquire));
    ++g->sample12.submitted;
    return VK_SUCCESS;
}

static int drain(Gpu *g, double *rate, int *queued) {
    report12(g);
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
        "mode=%c frames=%d fps=%.2f record_us=%.1f submit_us=%.1f send_us=%.1f feedback_us=%.1f gpu_wait_us=%.1f",
        g->buffered ? 'B' : 'A', n, *rate, g->timing.record * us, g->timing.submit * us,
        g->timing.send * us, g->timing.feedback * us, g->timing.gpu * us);
    return VK_SUCCESS;
}

static const struct {
    int (*create)(Gpu *, uint32_t, uint32_t, uint32_t);
    int (*flip)(Gpu *, BlackPad *, int *);
    int (*drain)(Gpu *, double *, int *);
} swap_ops = {chain, flip, drain};

const void *const black_swap = &swap_ops;

static int wait12(Gpu *g) {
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
} swap12_ops = {chain, submit12, publish, wait12, drain};

const void *const black_swap12 = &swap12_ops;
