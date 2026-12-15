#pragma once
#include "frame_message.h"
#include "latch_stats.h"

struct Session;
struct Slot {
    Session *session;
    AHardwareBuffer *buffer;
    Message feedback;
    bool pending;
};
struct Session {
    ASurfaceControl *layer;
    int refs, fd;
    bool detached;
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
    for (auto &slot : s->slots)
        if (slot.buffer)
            AHardwareBuffer_release(slot.buffer);
    ASurfaceControl_release(s->layer);
    close(s->fd);
    free(s);
}

static void complete(void *ctx, ASurfaceTransactionStats *stats) {
    auto *slot = (Slot *)ctx;
    Session *s = slot->session;
    Message msg = slot->feedback;
    int fence = ASurfaceTransactionStats_getPreviousReleaseFenceFd(stats, s->layer);
    int64_t latch = ASurfaceTransactionStats_getLatchTime(stats);
    pthread_mutex_lock(&lock);
    auto window = s->stats.add(latch);
    unsigned frame = s->stats.intervals + 1;
    bool deliver = !s->detached;
    if (deliver) {
        msg.pad = pad;
        msg.connected = attached;
    }
    pthread_mutex_unlock(&lock);
    __atomic_store_n(&slot->pending, false, __ATOMIC_RELEASE);
    if (deliver && send_packet(s->fd, &msg, msg.previous >= 0 ? fence : -1))
        shutdown(s->fd, SHUT_RDWR);
    if (fence >= 0)
        close(fence);
    if (window.intervals)
        LOG("frame=%u intervals=%u elapsed_ms=%.2f fps=%.2f max_ms=%.2f", frame,
            window.intervals, window.duration / 1e6, window.fps(), window.longest / 1e6);
    release(s);
}

static bool frames(Session *s, int w, int h) {
    Message msg = {};
    msg.type = CONNECTED;
    if (send_packet(s->fd, &msg, -1))
        return false;
    int previous = -1;
    AHardwareBuffer_Desc size = {};
    for (;;) {
        int fence;
        int rc = recv_packet(s->fd, &msg, &fence);
        if (rc)
            return rc == -EPIPE;
        if (msg.slot >= BLACK_SLOTS || msg.slot == previous ||
            (msg.type != PRESENT && (msg.type != REGISTER || previous >= 0 || fence >= 0))) {
            if (fence >= 0)
                close(fence);
            return false;
        }
        Slot &slot = s->slots[msg.slot];
        if (msg.type == REGISTER) {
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
            float sx = (float)w / size.width, sy = (float)h / size.height;
            float scale = sx < sy ? sx : sy;
            ASurfaceTransaction_setPosition(t, s->layer, (w - size.width * scale) / 2,
                                            (h - size.height * scale) / 2);
            ASurfaceTransaction_setScale(t, s->layer, scale, scale);
            ASurfaceTransaction_setEnableBackPressure(t, s->layer, true);
            ASurfaceTransaction_setZOrder(t, s->layer, 1);
            LOG("Frame %ux%u", size.width, size.height);
        }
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
