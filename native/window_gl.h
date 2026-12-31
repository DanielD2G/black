// Let the EGL window driver render directly into Android's display buffers.
// Images are borrowed until SurfaceFlinger releases them. The guest never
// sees private framebuffer names and the driver handles orientation.
#pragma once
#include <media/NdkImageReader.h>

typedef struct {
    BitmapSource source;
    AImageReader *reader;
    AImage *held[BLACK_SLOTS];
    AHardwareBuffer *slots[BLACK_SLOTS];
    int refs, retired;
    unsigned width, height;
} BlackWindow;

static void window_release(BitmapSource *source, int slot, int fence) {
    BlackWindow *w = (BlackWindow *)source;
    AImage_deleteAsync(w->held[slot], fence);
    w->held[slot] = NULL;
}

void black_window_drop(BlackWindow *w) {
    if (!w || --w->refs)
        return;
    for (int i = 0; i < BLACK_SLOTS; ++i) {
        if (w->held[i])
            AImage_delete(w->held[i]);
        if (w->slots[i])
            AHardwareBuffer_release(w->slots[i]);
    }
    if (w->reader)
        AImageReader_delete(w->reader);
    free(w);
}

static void window_retire(BitmapSource *source) {
    BlackWindow *w = (BlackWindow *)source;
    // A resize drops the slot table, but the display may still be using
    // the last image. Never queue this window's buffers again.
    w->retired = 1;
    black_window_drop(w);
}

// Registered images stay pinned until the whole slot table is retired.
// A replacement will be assigned its own slot, never the removed one's.
static void window_removed(void *context, AImageReader *reader, AHardwareBuffer *buffer) {
    (void)context;
    (void)reader;
    (void)buffer;
}

BlackWindow *black_window_new(EGLDisplay d, EGLConfig config, int width, int height, EGLSurface *surface) {
    open_early();
    pthread_mutex_lock(&input_lock);
    int supported = active && (active->takes & TAKES_LATE_REGISTER);
    pthread_mutex_unlock(&input_lock);
    if (!supported)
        return NULL;
    BlackWindow *w = calloc(1, sizeof(*w));
    if (!w)
        return NULL;
    w->source = (BitmapSource){window_release, window_retire};
    w->width = width;
    w->height = height;
    w->refs = 1;
    const uint64_t usage = AHARDWAREBUFFER_USAGE_CPU_READ_RARELY | AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE;
    ANativeWindow *window = NULL;
    AImageReader_BufferRemovedListener listener = {NULL, window_removed};
    if (AImageReader_newWithUsage(width, height, AIMAGE_FORMAT_RGBA_8888, usage, 3, &w->reader) ||
        AImageReader_setBufferRemovedListener(w->reader, &listener) ||
        AImageReader_getWindow(w->reader, &window) ||
        (*surface = eglCreateWindowSurface(d, config, window, NULL)) == EGL_NO_SURFACE) {
        fprintf(stderr, "compat bitmap EGL window unavailable\n");
        black_window_drop(w);
        return NULL;
    }
    return w;
}

static int window_send(BlackWindow *w, BlackBitmap *b, EGLSurface surface, AHardwareBuffer **front, int *fence) {
    int rc = bitmap_complete(b);
    if (rc)
        return rc;
    if (b->source != &w->source) {
        if (b->width) {
            rc = black_present_resize(b->display);
            if (rc)
                return rc;
            discard_images(b);
        }
        ++w->refs;
        b->source = &w->source;
        b->width = w->width;
        b->height = w->height;
        fprintf(stderr, "compat bitmap display width=%u height=%u direct=1\n", w->width, w->height);
    }
    if (!eglSwapBuffers(eglGetCurrentDisplay(), surface))
        return -EIO;
    AImage *image = NULL;
    int ready = -1;
    if (AImageReader_acquireNextImageAsync(w->reader, &image, &ready))
        return -EIO;
    AHardwareBuffer *buffer = NULL;
    rc = -EIO;
    if (AImage_getHardwareBuffer(image, &buffer))
        goto fail;
    int i = 0;
    while (i < BLACK_SLOTS && w->slots[i] && w->slots[i] != buffer)
        ++i;
    if (i == BLACK_SLOTS || w->held[i])
        goto fail;
    if (!w->slots[i]) {
        unsigned busy = b->previous < 0 ? 0 : 1u << b->previous;
        rc = register_image(b->display, i, buffer, busy);
        if (rc)
            goto fail;
        AHardwareBuffer_acquire(buffer);
        w->slots[i] = buffer;
    }
    rc = bitmap_submit(b, i, ready);
    if (rc)
        goto fail;
    w->held[i] = image;
    AHardwareBuffer_acquire(buffer);
    *front = buffer;
    *fence = ready;
    return 0;
fail:
    AImage_deleteAsync(image, ready);
    return rc;
}

int black_window_present(BlackWindow *w, BlackBitmap **state, EGLSurface surface,
                         AHardwareBuffer **front, int *fence) {
    if (w->retired)
        return 1;
    int rc = bitmap_open(state, 1);
    if (rc)
        return rc;
    rc = window_send(w, *state, surface, front, fence);
    if (rc) {
        fprintf(stderr, "compat bitmap EGL swap failed: %d\n", rc);
        black_bitmap_close(*state);
        *state = NULL;
    }
    return rc;
}
