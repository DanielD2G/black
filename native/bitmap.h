// A guest window with a CPU-readable front buffer. Keep its bitmap available
// to GDI after SwapBuffers. The display can retain a slot beyond its feedback.
#pragma once
#include <stdio.h>
#include <time.h>

enum { BITMAP_SLOTS = 3 };
// A window producer owns its own swapchain. Its slots are returned with
// display release fences, not by rotating the three CPU-copy buffers.
typedef struct BitmapSource {
    void (*release)(struct BitmapSource *, int slot, int fence);
    void (*retire)(struct BitmapSource *);
} BitmapSource;
typedef struct {
    BlackPresenter *display;
    BitmapSource *source;
    AHardwareBuffer *images[BITMAP_SLOTS];
    int fences[BITMAP_SLOTS];
    uint32_t width, height;
    int previous, pending;
    int64_t sent_ns;
    int stats, blit;
    uint64_t count;
} BlackBitmap;

static void discard_images(BlackBitmap *b) {
    if (b->source) {
        b->source->retire(b->source);
        b->source = NULL;
    }
    for (int i = 0; i < BITMAP_SLOTS; ++i) {
        if (b->fences[i] >= 0)
            close(b->fences[i]);
        b->fences[i] = -1;
        if (b->images[i])
            AHardwareBuffer_release(b->images[i]);
        b->images[i] = NULL;
    }
    b->previous = -1;
}

static int bitmap_complete(BlackBitmap *b);

void black_bitmap_close(BlackBitmap *b) {
    if (b) {
        bitmap_complete(b);
        discard_images(b);
        black_present_close(b->display);
        free(b);
    }
}

static int bitmap_size(BlackBitmap *b, uint32_t w, uint32_t h) {
    if (b->width) {
        int rc = black_present_resize(b->display);
        if (rc)
            return rc;
        discard_images(b);
    }
    AHardwareBuffer_Desc desc = {
        .width = w, .height = h, .layers = 1,
        .format = AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM,
        .usage = AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN | AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE |
                 AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY};
    const uint64_t cpu = desc.usage;
    if (b->blit)
        desc.usage |= AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT | AHARDWAREBUFFER_USAGE_CPU_READ_RARELY;
    for (int i = 0; i < BITMAP_SLOTS; ++i) {
        int rc = AHardwareBuffer_allocate(&desc, &b->images[i]);
        if (rc && !i && b->blit) {
            b->blit = 0;
            desc.usage = cpu;
            rc = AHardwareBuffer_allocate(&desc, &b->images[i]);
        }
        if (!rc)
            rc = black_present_register(b->display, i, b->images[i]);
        if (rc)
            return rc;
    }
    b->width = w;
    b->height = h;
    fprintf(stderr, "compat bitmap display width=%u height=%u\n", w, h);
    return 0;
}

// Do not stall the guest while the compositor displays the last GPU copy.
// Drain its feedback before touching the next slot. This keeps at most one
// submission outstanding and leaves the old release fence protocol intact.
static int bitmap_complete(BlackBitmap *b) {
    int slot = b->pending;
    if (slot < 0)
        return 0;
    BlackFrame frame;
    b->pending = -1;
    int rc = black_present_wait(b->display, &frame, 5000);
    if (rc)
        return rc;
    if (frame.shown != slot || frame.released != b->previous) {
        if (frame.release_fd >= 0)
            close(frame.release_fd);
        return -EPROTO;
    }
    if (frame.released >= 0) {
        if (b->source)
            b->source->release(b->source, frame.released, frame.release_fd);
        else
            b->fences[frame.released] = frame.release_fd;
    }
    b->previous = slot;
    if (b->stats)
        fprintf(stderr, "compat bitmap count=%llu sent_ns=%lld present_ns=%lld\n",
                (unsigned long long)++b->count, (long long)b->sent_ns,
                (long long)frame.present_ns);
    return 0;
}

static int bitmap_submit(BlackBitmap *b, int slot, int ready) {
    struct timespec sent;
    if (b->stats)
        clock_gettime(CLOCK_MONOTONIC, &sent);
    int rc = black_present_submit_policy(b->display, slot, ready, 1, 0);
    if (!rc) {
        b->pending = slot;
        if (b->stats)
            b->sent_ns = sent.tv_sec * 1000000000LL + sent.tv_nsec;
    }
    return rc;
}

static int bitmap_send(BlackBitmap *b, const uint32_t *rgba, uint32_t w, uint32_t h) {
    int feedback = bitmap_complete(b);
    if (feedback)
        return feedback;
    if (b->source || w != b->width || h != b->height) {
        int rc = bitmap_size(b, w, h);
        if (rc)
            return rc;
    }
    int slot = (b->previous + 1) % BITMAP_SLOTS;
    if (b->fences[slot] >= 0) {
        struct pollfd wait = {.fd = b->fences[slot], .events = POLLIN};
        int rc = TEMP_FAILURE_RETRY(poll(&wait, 1, 3000));
        if (rc != 1 || wait.revents != POLLIN)
            return rc < 0 ? -errno : rc == 0 ? -ETIMEDOUT : -EIO;
        close(b->fences[slot]);
        b->fences[slot] = -1;
    }
    AHardwareBuffer *image = b->images[slot];
    int ready = -1, rc = 0;
    if (!rgba) {
        if (!b->blit || !bitmap_blit(image, w, h)) {
            b->blit = 0;
            return 1; // no submission, retry the same slot with CPU pixels
        }
        if (b->blit == 1) {
            fprintf(stderr, "compat bitmap GPU blit width=%u height=%u\n", w, h);
            b->blit = 2;
        }
    } else {
        AHardwareBuffer_Desc desc;
        AHardwareBuffer_describe(image, &desc);
        if (desc.stride < w)
            return -EINVAL;
        void *ptr;
        rc = AHardwareBuffer_lock(image, AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN, -1, NULL, &ptr);
        if (rc)
            return rc;
        for (size_t y = 0; y < h; ++y)
            memcpy((uint32_t *)ptr + y * desc.stride, rgba + y * w, w * sizeof(*rgba));
        rc = AHardwareBuffer_unlock(image, &ready);
    }
    if (!rc)
        rc = bitmap_submit(b, slot, ready);
    if (ready >= 0)
        close(ready);
    if (rc)
        return rc;
    return rgba ? bitmap_complete(b) : 0;
}

static int bitmap_open(BlackBitmap **state, int blit) {
    if (!*state) {
        BlackBitmap *b = (BlackBitmap *)calloc(1, sizeof(*b));
        if (!b)
            return -ENOMEM;
        for (int i = 0; i < BITMAP_SLOTS; ++i)
            b->fences[i] = -1;
        b->previous = b->pending = -1;
        b->blit = blit;
        b->display = black_present_open_local();
        if (!b->display) {
            int err = errno;
            free(b);
            return err ? -err : -EIO;
        }
        const char *stats = getenv("BLACK_LOAD_STATS");
        b->stats = stats && !strcmp(stats, "1");
        *state = b;
    }
    return 0;
}

int black_bitmap_present(BlackBitmap **state, const uint32_t *rgba, uint32_t w, uint32_t h) {
    int rc = bitmap_open(state, !rgba);
    if (rc)
        return rc;
    rc = bitmap_send(*state, rgba, w, h);
    if (rc < 0) {
        black_bitmap_close(*state);
        *state = NULL;
    }
    return rc;
}

// Valid until the next swap. Retain the image independently of the
// presenter so a resize or teardown cannot invalidate a pending GDI read.
AHardwareBuffer *black_bitmap_front(BlackBitmap *b) {
    AHardwareBuffer *image = b->images[b->pending >= 0 ? b->pending : b->previous];
    AHardwareBuffer_acquire(image);
    return image;
}
