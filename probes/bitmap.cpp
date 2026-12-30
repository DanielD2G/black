// Exercise the Android bitmap swap path with a compositor that withholds
// feedback until present_wait. No EGL driver or device is required.
#include <cassert>
#include <cerrno>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <initializer_list>
#include <poll.h>
#include <unistd.h>
#define TEMP_FAILURE_RETRY(expr) (expr)

enum {
    AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM = 1,
    AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN = 2,
    AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE = 4,
    AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY = 8,
    AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT = 16,
    AHARDWAREBUFFER_USAGE_CPU_READ_RARELY = 32
};

struct AHardwareBuffer_Desc {
    unsigned width, height, layers, format;
    uint64_t usage;
    unsigned stride;
};
struct AHardwareBuffer {
    AHardwareBuffer_Desc desc;
    unsigned refs = 1;
    uint32_t pixels[32]{};
};
struct BlackPresenter {
    int shown = -1, pending = -1;
    AHardwareBuffer *slots[6]{};
};
struct BlackFrame {
    int shown, released, release_fd;
    int64_t present_ns;
};

static bool can_blit, invalid;
static unsigned allocated, completed;
static int AHardwareBuffer_allocate(const AHardwareBuffer_Desc *desc, AHardwareBuffer **out) {
    assert(desc->width <= 8 && desc->height <= 4);
    *out = new AHardwareBuffer{*desc};
    (*out)->desc.stride = 8;
    ++allocated;
    return 0;
}
static void AHardwareBuffer_describe(AHardwareBuffer *b, AHardwareBuffer_Desc *out) { *out = b->desc; }
static void AHardwareBuffer_acquire(AHardwareBuffer *b) { ++b->refs; }
static void AHardwareBuffer_release(AHardwareBuffer *b) {
    if (!--b->refs) {
        --allocated;
        delete b;
    }
}
static int AHardwareBuffer_lock(AHardwareBuffer *b, int, int, void *, void **dest) {
    *dest = b->pixels;
    return 0;
}
static int AHardwareBuffer_unlock(AHardwareBuffer *, int *fd) { *fd = -1; return 0; }
static BlackPresenter *black_present_open_local() { return new BlackPresenter; }
static void black_present_close(BlackPresenter *p) { delete p; }
static int black_present_register(BlackPresenter *p, int i, AHardwareBuffer *b) {
    assert(!p->slots[i]);
    p->slots[i] = b;
    return 0;
}
static int black_present_resize(BlackPresenter *p) {
    assert(p->pending < 0);
    *p = {};
    return 0;
}
static int black_present_submit_policy(BlackPresenter *p, int i, int, int interval, int flags) {
    assert(p->pending < 0 && p->shown != i && p->slots[i] && interval == 1 && !flags);
    p->pending = i;
    return 0;
}
static int black_present_wait(BlackPresenter *p, BlackFrame *f, int) {
    assert(p->pending >= 0);
    *f = {p->pending, invalid ? p->pending : p->shown, -1, 123456};
    p->shown = p->pending;
    p->pending = -1;
    ++completed;
    return 0;
}
static int bitmap_blit(AHardwareBuffer *b, int w, int h) {
    assert(b->desc.usage & AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT);
    assert(w == int(b->desc.width) && h == int(b->desc.height));
    b->pixels[0] = completed;
    return can_blit;
}
#include "../native/bitmap.h"

int main() {
    BlackBitmap *b = nullptr;
    can_blit = true;
    for (unsigned i = 0; i < 10; ++i) {
        assert(!black_bitmap_present(&b, nullptr, i < 5 ? 5 : 4, 4));
        assert(completed == i && allocated == 3);
        AHardwareBuffer *front = black_bitmap_front(b);
        assert(front->pixels[0] == i);
        AHardwareBuffer_release(front);
    }

    // A failed blit must neither submit a frame nor consume the next slot.
    can_blit = false;
    assert(black_bitmap_present(&b, nullptr, 4, 4) == 1 && completed == 10);
    uint32_t cpu[16]{};
    cpu[4] = 123;
    assert(!black_bitmap_present(&b, cpu, 4, 4) && completed == 11);
    assert(b->images[b->previous]->pixels[8] == 123);
    black_bitmap_close(b);
    assert(!allocated);

    // Keep an acquired GDI front alive even if the next swap loses its session.
    b = nullptr;
    can_blit = true;
    assert(!black_bitmap_present(&b, nullptr, 4, 4));
    AHardwareBuffer *front = black_bitmap_front(b);
    invalid = true;
    assert(black_bitmap_present(&b, nullptr, 4, 4) == -EPROTO);
    assert(!b && allocated == 1 && front->pixels[0] == 11);
    AHardwareBuffer_release(front);
    assert(!allocated);
    invalid = false;

    assert(!black_bitmap_present(&b, nullptr, 4, 4));
    black_bitmap_close(b);
    assert(completed == 13 && !allocated);

    // The window producer can own slots outside the CPU ring. Exactly one
    // feedback is due per swap. Switching to a CPU front retires the source.
    b = nullptr;
    assert(!bitmap_open(&b, 1));
    static int released = -1, retired = 0;
    BitmapSource source{
        [](BitmapSource *, int i, int fd) { assert(fd == -1); released = i; },
        [](BitmapSource *) { ++retired; }
    };
    AHardwareBuffer image{};
    b->source = &source;
    b->width = b->height = 4;
    for (int i : {5, 3}) {
        assert(!black_present_register(b->display, i, &image));
        assert(!bitmap_submit(b, i, -1));
        assert(!bitmap_complete(b));
    }
    assert(released == 5 && !retired);
    assert(!black_bitmap_present(&b, cpu, 4, 4));
    assert(retired == 1 && !b->source);
    black_bitmap_close(b);
    assert(!allocated && retired == 1);
}
