#pragma once
#include "frame_message.h"
#include "frame_pacing.h"
#include "latch_stats.h"
#include "present_fences.h"

struct Session;
struct Slot {
    Session *session;
    AHardwareBuffer *buffer;
    Message feedback;
    bool pending, ready;
    int release_fd, present_fd;
};
struct Session {
    ASurfaceControl *layer;
    int refs, fd;
    bool detached;
    bool local, measure;
    unsigned preferred;
    int acknowledged;
    FramePacing pacing;
    PresentFences fences;
    LatchStats stats;
    Slot slots[BLACK_SLOTS];
};

// SurfaceFlinger may call back after the socket or the window has gone away.
static void release(Session *s) {
    if (__atomic_sub_fetch(&s->refs, 1, __ATOMIC_ACQ_REL))
        return;
    const auto &stats = s->stats;
    if (stats.intervals) {
        LOG("latches=%u fps=%.2f p50_ms=%.2f p95_ms=%.2f over_1024ms=%u max_ms=%.2f",
            stats.intervals + 1, stats.intervals * 1e9 / (stats.last - stats.first),
            stats.percentile_ms(50), stats.percentile_ms(95), stats.bins[LatchStats::limit],
            stats.longest / 1e6);
    }
    s->fences.clear();
    for (auto &slot : s->slots) {
        if (slot.ready) {
            if (slot.release_fd >= 0) close(slot.release_fd);
            if (slot.present_fd >= 0) close(slot.present_fd);
        }
        if (slot.buffer)
            AHardwareBuffer_release(slot.buffer);
    }
    ASurfaceControl_release(s->layer);
    close(s->fd);
    free(s);
}

// SurfaceControl can invoke completions on different threads. Preserve the
// submission order of the release fences even when a mailbox frame is replaced.
static void deliver_ready(Session *s) {
    for (;;) {
        Slot *next = nullptr;
        for (auto &slot : s->slots)
            if (slot.ready && slot.feedback.previous == s->acknowledged)
                next = &slot;
        if (!next) return;
        Message msg = next->feedback;
        if (s->measure) {
            int64_t timestamp = s->fences.sample(next->present_fd);
            memcpy(&msg.pad, &timestamp, sizeof(timestamp));
        } else if (!s->local) {
            msg.pad = pad;
            msg.connected = attached;
        }
        int fence = next->release_fd;
        next->ready = false;
        s->acknowledged = msg.slot;
        __atomic_store_n(&next->pending, false, __ATOMIC_RELEASE);
        int rc = send_packet(s->fd, &msg, msg.previous >= 0 ? fence : -1);
        if (fence >= 0) close(fence);
        if (rc) {
            shutdown(s->fd, SHUT_RDWR);
            return;
        }
    }
}

static void complete(void *ctx, ASurfaceTransactionStats *stats) {
    auto *slot = (Slot *)ctx;
    Session *s = slot->session;
    int fence = ASurfaceTransactionStats_getPreviousReleaseFenceFd(stats, s->layer);
    int present = s->measure ? ASurfaceTransactionStats_getPresentFenceFd(stats) : -1;
    int64_t latch = ASurfaceTransactionStats_getLatchTime(stats);
    pthread_mutex_lock(&lock);
    auto window = s->stats.add(latch);
    unsigned frame = s->stats.intervals + 1;
    if (!s->detached) {
        slot->release_fd = fence;
        slot->present_fd = present;
        slot->ready = true;
        deliver_ready(s);
    } else {
        if (fence >= 0) close(fence);
        if (present >= 0) close(present);
    }
    pthread_mutex_unlock(&lock);
    if (window.intervals)
        LOG("frame=%u intervals=%u elapsed_ms=%.2f fps=%.2f max_ms=%.2f", frame,
            window.intervals, window.duration / 1e6, window.fps(), window.longest / 1e6);
    release(s);
}

static void pace(Session *s, ASurfaceTransaction *t, const Message &msg) {
    pthread_mutex_lock(&lock);
    DisplayTiming display = timing;
    pthread_mutex_unlock(&lock);
    auto &p = s->pacing;
    unsigned interval = msg.connected;
    PresentMode mode = FramePacing::policy(interval, black_present_flags(&msg));
    if (!p.configured || p.mode != mode) {
        ASurfaceTransaction_setEnableBackPressure(t, s->layer, interval != 0);
        p.mode = mode;
        p.configured = true;
    }
    if (display.requested != p.requested) {
        ASurfaceTransaction_setFrameRate(t, s->layer, display.requested,
                                         ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_DEFAULT);
        p.requested = display.requested;
    }
    int64_t target = p.schedule(interval, display, monotonic_ns(), s->preferred);
    if (target)
        ASurfaceTransaction_setDesiredPresentTime(t, target);
}

template<class Start>
static bool frames(Session *s, int w, int h, Start start) {
    Message msg = {};
    msg.type = CONNECTED;
    if (send_packet(s->fd, &msg, -1))
        return false;
    int previous = -1;
    s->acknowledged = -1;
    AHardwareBuffer_Desc size = {};
    for (;;) {
        int fence;
        int rc = recv_packet(s->fd, &msg, &fence);
        if (rc)
            return rc == -EPIPE;
        if (msg.type == INPUT_REQUEST && !s->local && !size.width && fence < 0) {
            int fd = share_input();
            if (fd < 0) return false;
            s->local = true;
            s->preferred = msg.slot >= 24 && msg.slot <= 240 ? msg.slot : 0;
            s->measure = msg.connected != 0;
            start(true);
            msg = {};
            msg.type = INPUT_READY;
            msg.connected = 1;
            msg.slot = TAKES_VIBRATE | TAKES_NOTICE | TAKES_SCALER | TAKES_LATE_REGISTER;
            rc = send_packet(s->fd, &msg, fd);
            close(fd);
            if (rc) return false;
            continue;
        }
        if (msg.type == RESIZE && s->local && fence < 0) {
            // SurfaceFlinger keeps the image that it shows.
            for (auto &slot : s->slots) {
                if (__atomic_load_n(&slot.pending, __ATOMIC_ACQUIRE))
                    return false;
                if (slot.buffer)
                    AHardwareBuffer_release(slot.buffer);
                slot.buffer = nullptr;
            }
            pthread_mutex_lock(&lock);
            s->acknowledged = previous = -1;
            pthread_mutex_unlock(&lock);
            size = {};
            if (send_packet(s->fd, &msg, -1))
                return false;
            continue;
        }
        if (msg.type == VIBRATE && s->local && fence < 0) {
            player.vibrate({msg.pad.lt, msg.pad.rt});
            continue;
        }
        if (msg.type == SCALER && s->local && fence < 0) {
            hear_scaler(msg);
            continue;
        }
        if (msg.type == NOTICE && s->local && fence >= 0) {
            player.show(fence);
            continue;
        }
        bool present = s->local ? msg.type == PRESENT_POLICY && msg.connected <= 4
                                : msg.type == PRESENT;
        if (msg.slot >= BLACK_SLOTS || msg.slot == previous ||
            (!present && (msg.type != REGISTER || (!s->local && previous >= 0) || fence >= 0))) {
            if (fence >= 0)
                close(fence);
            return false;
        }
        Slot &slot = s->slots[msg.slot];
        if (msg.type == REGISTER) {
            if (!s->local && !size.width) start(false);
            if (slot.buffer || AHardwareBuffer_recvHandleFromUnixSocket(s->fd, &slot.buffer))
                return false;
            AHardwareBuffer_Desc desc;
            AHardwareBuffer_describe(slot.buffer, &desc);
            if (!desc.width || !desc.height || desc.width > 8192 || desc.height > 8192 ||
                desc.layers != 1 || desc.format != AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM ||
                !(desc.usage & AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE) ||
                (size.width && (size.width != desc.width || size.height != desc.height)))
                return false;
            size = desc;
            slot.session = s;
            msg.type = REGISTERED;
            if (send_packet(s->fd, &msg, -1))
                return false;
            continue;
        }
        if (!slot.buffer || __atomic_exchange_n(&slot.pending, true, __ATOMIC_ACQ_REL)) {
            if (fence >= 0)
                close(fence);
            return false;
        }
        slot.feedback = {COMPLETE, msg.slot, (int8_t)previous, 0, {}};
        ASurfaceTransaction *t = ASurfaceTransaction_create();
        if (previous < 0) {
            double sx = (double)w / size.width, sy = (double)h / size.height;
            double scale = sx < sy ? sx : sy;
            ASurfaceTransaction_setPosition(t, s->layer, (w - size.width * scale) / 2,
                                            (h - size.height * scale) / 2);
            ASurfaceTransaction_setScale(t, s->layer, scale, scale);
            if (!s->local) ASurfaceTransaction_setEnableBackPressure(t, s->layer, true);
            ASurfaceTransaction_setZOrder(t, s->layer, 1);
            // DXGI ignores alpha in window swapchains. An opaque layer also lets
            // SurfaceFlinger drop everything it covers instead of blending it.
            ASurfaceTransaction_setBufferTransparency(t, s->layer, ASURFACE_TRANSACTION_TRANSPARENCY_OPAQUE);
            LOG("Frame %ux%u", size.width, size.height);
        }
        if (s->local) pace(s, t, msg);
        ASurfaceTransaction_setBuffer(t, s->layer, slot.buffer, fence);
        __atomic_add_fetch(&s->refs, 1, __ATOMIC_RELAXED);
        ASurfaceTransaction_setOnComplete(t, &slot, complete);
        ASurfaceTransaction_apply(t);
        ASurfaceTransaction_delete(t);
        previous = msg.slot;
    }
}

static void detach(Session *s) {
    pthread_mutex_lock(&lock);
    s->detached = true;
    pthread_mutex_unlock(&lock);
    ASurfaceTransaction *t = ASurfaceTransaction_create();
    ASurfaceTransaction_reparent(t, s->layer, nullptr);
    ASurfaceTransaction_apply(t);
    ASurfaceTransaction_delete(t);
}
