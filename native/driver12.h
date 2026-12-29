#pragma once
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <vulkan/vulkan.h>
#include "trial12.h"

// The driver takes almost half of the time that it takes to record a frame. The
// device only writes its calls down, and a thread of its own makes them in the
// same order. This covers command buffers, the resets of their pools and the
// submissions. Everything else still goes to the driver right away, so what the
// device resets, destroys or reads must have left the ring before. A batch counts
// as finished only then, see fence_status12, and that covers all that waits for a
// batch.
//
// A command buffer that works this way is a Dictated12 in disguise. Like those
// of the driver it begins with a word that says whose it is. A driver that gets it
// by mistake takes the next word for its object, which stops it right there.
enum { DICTATION12 = 8 << 20, SHOWN12 = 1 << 10, POSTS12 = 32 };
static const uint64_t DICTATED12 = UINT64_C(0x6e776f6420657469);

// Why the device had to wait for the driver's thread.
typedef enum {
    DRAIN_FULL12,   // The ring had no room.
    DRAIN_FENCE12,  // Someone waits for a batch that the driver does not have yet.
    DRAIN_EXPORT12, // Exporting a semaphore or fence on the recording thread.
    DRAIN_SEND12,   // The compositor must have received this particular slot.
    DRAIN_QUERY12,  // The program reads the result of a query.
    DRAIN_IDLE12,   // The device stops, or its images change.
    DRAIN_SPARSE12, // Pages of memory change behind an image.
    DRAIN_WHOLE12,  // A call that the ring does not take.
    DRAIN_TRIAL12,  // The next calls go to the driver at once.
    DRAIN_OTHERS12, // Any of these, but on a thread that does not record. See driver_stats12.h.
    DRAINS12
} Drain12;

typedef struct {
    _Atomic uint64_t fence, at;
} Post12;

typedef struct Driver12 {
    // Only the device. Positions grow forever.
    uint8_t *ring;
    uint64_t write, shown, room;
    pthread_mutex_t lock;
    pthread_cond_t work, done;
    // The position that each of the last submissions ends at.
    Post12 posts[POSTS12];
    _Atomic uint64_t posted;
    _Atomic uint64_t drains[DRAINS12], drain_ns[DRAINS12];
    _Atomic uintptr_t recorder; // Whose waits count under their own name. Zero is anybody.
    _Alignas(128) _Atomic uint64_t head;
    atomic_int stop;
    _Atomic uint64_t need; // The first position that someone sleeps for.
    _Alignas(128) _Atomic uint64_t tail;
    atomic_int sleeping, error;
    int breath;
    // Only the thread that makes the calls writes these.
    _Atomic uint64_t calls, sleeps, doze_ns, cpu_ns;
} Driver12;

typedef struct {
    VkPipelineLayout layout;
    VkShaderStageFlags stages;
    uint32_t offset, size;
} PushConstants12;

typedef struct {
    uint64_t magic;
    void *none;
    VkCommandBuffer cmd;
    Driver12 *driver;
    // Last push on this recording. Small offsets of shader views often repeat.
    PushConstants12 push;
    uint8_t constants[32];
} Dictated12;

typedef void (*Play12)(Driver12 *, VkCommandBuffer, const void *);
typedef struct {
    Play12 play;
    VkCommandBuffer cmd;
    uint64_t size;
} Call12;

// Sleeps for a moment while the word stays the same, without the cost of a
// busy loop. The kernel wakes the core at regular intervals too.
static uint64_t doze12(_Atomic uint64_t *word, uint64_t old) {
#if defined(__aarch64__) && !defined(__SANITIZE_THREAD__)
    uint64_t now;
    // WFE may return because the producer advanced. Consume the new
    // position with acquire ordering before checking the clock or parking.
    __asm__ volatile("ldaxr %0, [%1]\n cmp %0, %2\n b.ne 1f\n wfe\n ldar %0, [%1]\n1:\n"
                     : "=&r"(now) : "r"(word), "r"(old) : "cc", "memory");
    return now;
#else
    (void)old;
    return atomic_load_explicit(word, memory_order_acquire);
#endif
}

static uint64_t driver_clock12(clockid_t clock) {
    struct timespec ts;
    clock_gettime(clock, &ts);
    return ts.tv_sec * UINT64_C(1000000000) + ts.tv_nsec;
}

static void add_relaxed12(_Atomic uint64_t *count, uint64_t n) {
    atomic_store_explicit(count, atomic_load_explicit(count, memory_order_relaxed) + n, memory_order_relaxed);
}

// How long each side looks at the other before it goes to sleep.
enum { DOZE_NS12 = 100000 };

static void show12(Driver12 *d) {
    if (d->shown == d->write)
        return;
    d->shown = d->write;
    atomic_store(&d->head, d->write);
    if (atomic_load(&d->sleeping)) {
        pthread_mutex_lock(&d->lock);
        pthread_cond_signal(&d->work);
        pthread_mutex_unlock(&d->lock);
    }
}

static void init_clock12(pthread_cond_t *c) {
#ifdef __APPLE__
    pthread_cond_init(c, NULL);
#else
    pthread_condattr_t monotonic;
    pthread_condattr_init(&monotonic);
    pthread_condattr_setclock(&monotonic, CLOCK_MONOTONIC);
    pthread_cond_init(c, &monotonic);
    pthread_condattr_destroy(&monotonic);
#endif
}

static void wait_done12(Driver12 *d, uint64_t limit) {
    if (limit == UINT64_MAX) {
        pthread_cond_wait(&d->done, &d->lock);
        return;
    }
#ifdef __APPLE__
    const uint64_t now = driver_clock12(CLOCK_MONOTONIC), left = limit > now ? limit - now : 0;
    const struct timespec span = {(time_t)(left / 1000000000), (long)(left % 1000000000)};
    pthread_cond_timedwait_relative_np(&d->done, &d->lock, &span);
#else
    const struct timespec until = {(time_t)(limit / 1000000000), (long)(limit % 1000000000)};
    pthread_cond_timedwait(&d->done, &d->lock, &until);
#endif
}

// Waits until the driver has everything before this position, or until the
// clock says `limit`. Any thread may, for what the device has shown.
static int await_driver12(Driver12 *d, uint64_t at, uint64_t limit, Drain12 why) {
    uint64_t tail = atomic_load_explicit(&d->tail, memory_order_acquire);
    if (tail >= at)
        return 1;
    const uint64_t start = driver_clock12(CLOCK_MONOTONIC);
    uint64_t now = start;
    while (now < limit && now - start < DOZE_NS12 && (tail = doze12(&d->tail, tail)) < at)
        now = driver_clock12(CLOCK_MONOTONIC);
    if (tail < at && now < limit) {
        pthread_mutex_lock(&d->lock);
        while ((tail = atomic_load(&d->tail)) < at && driver_clock12(CLOCK_MONOTONIC) < limit) {
            if (atomic_load(&d->need) > at)
                atomic_store(&d->need, at);
            if (atomic_load(&d->tail) < at)
                wait_done12(d, limit);
        }
        pthread_mutex_unlock(&d->lock);
    }
    const uintptr_t recorder = atomic_load_explicit(&d->recorder, memory_order_relaxed);
    if (recorder && recorder != (uintptr_t)pthread_self())
        why = DRAIN_OTHERS12;
    atomic_fetch_add_explicit(&d->drains[why], 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&d->drain_ns[why], driver_clock12(CLOCK_MONOTONIC) - start, memory_order_relaxed);
    return tail >= at;
}

// The driver gets all that is written. Only the thread that has the device.
static void settle_driver12(Driver12 *d, Drain12 why) {
    if (!d)
        return;
    show12(d);
    await_driver12(d, d->write, UINT64_MAX, why);
}

// Room for a call and what it needs. It is complete once the next one begins.
static void *dictate12(Driver12 *d, VkCommandBuffer cmd, Play12 play, size_t size) {
    size = (sizeof(Call12) + size + 7) & ~(size_t)7;
    if (d->write - d->shown >= SHOWN12)
        show12(d);
    uint64_t at = d->write % DICTATION12, skip = 0;
    // No call goes around the end.
    if (at + size + sizeof(Call12) > DICTATION12)
        skip = DICTATION12 - at;
    if (d->write + skip + size - d->room > DICTATION12) {
        show12(d);
        await_driver12(d, d->write + skip + size - DICTATION12, UINT64_MAX, DRAIN_FULL12);
        d->room = atomic_load_explicit(&d->tail, memory_order_acquire);
    }
    if (skip) {
        *(Call12 *)(d->ring + at) = (Call12){.size = skip};
        d->write += skip;
        at = 0;
    }
    Call12 *call = (Call12 *)(d->ring + at);
    *call = (Call12){play, cmd, size};
    d->write += size;
    return call + 1;
}

// Nobody can answer the device anymore when a call fails. The error stays, no call
// after it is made, and all that ask for a batch from then on get it.
static void failed12(Driver12 *d, const char *call, VkResult rc) {
    if (rc == VK_SUCCESS)
        return;
    fprintf(stderr, "Vulkan %s returned %d on the driver's thread\n", call, rc);
    atomic_store_explicit(&d->error, rc, memory_order_release);
}

static VkResult driver_error12(Driver12 *d) {
    return d ? atomic_load_explicit(&d->error, memory_order_acquire) : VK_SUCCESS;
}

static void tell_done12(Driver12 *d) {
    pthread_mutex_lock(&d->lock);
    atomic_store(&d->need, UINT64_MAX);
    pthread_cond_broadcast(&d->done);
    pthread_mutex_unlock(&d->lock);
}

// Makes the calls that are there and those that come soon. Returns now and then,
// and zero at the end.
int black_drive12(Driver12 *d) {
    const uint8_t *const ring = d->ring; // The device writes beside the pointer for every call.
    uint64_t at = atomic_load_explicit(&d->tail, memory_order_relaxed);
    for (;;) {
        uint64_t head = atomic_load_explicit(&d->head, memory_order_acquire);
        if (head == at) {
            const uint64_t start = driver_clock12(CLOCK_MONOTONIC);
            uint64_t now;
            do {
                head = doze12(&d->head, at);
                now = driver_clock12(CLOCK_MONOTONIC);
            } while (head == at && now - start < DOZE_NS12);
            add_relaxed12(&d->doze_ns, now - start);
        }
        if (head == at) {
            pthread_mutex_lock(&d->lock);
            atomic_store(&d->sleeping, 1);
            add_relaxed12(&d->sleeps, 1);
            while (atomic_load(&d->head) == at && !atomic_load(&d->stop))
                pthread_cond_wait(&d->work, &d->lock);
            atomic_store(&d->sleeping, 0);
            pthread_mutex_unlock(&d->lock);
            return atomic_load(&d->head) != at;
        }
        while (at != head) {
            const Call12 *call = (const Call12 *)(ring + at % DICTATION12);
            if (call->play) {
                if (!atomic_load_explicit(&d->error, memory_order_relaxed))
                    call->play(d, call->cmd, call + 1);
                add_relaxed12(&d->calls, 1);
            }
            at += call->size;
            atomic_store_explicit(&d->tail, at, memory_order_release);
            if (at >= atomic_load_explicit(&d->need, memory_order_relaxed))
                tell_done12(d);
        }
        // Whoever went to sleep meanwhile either saw the tail or is seen here.
        atomic_thread_fence(memory_order_seq_cst);
        if (at >= atomic_load_explicit(&d->need, memory_order_relaxed))
            tell_done12(d);
        if (d->breath) {
            d->breath = 0;
            return 1;
        }
    }
}

static void free_driver12(Driver12 *d) {
    if (!d)
        return;
    pthread_cond_destroy(&d->done);
    pthread_cond_destroy(&d->work);
    pthread_mutex_destroy(&d->lock);
    free(d->ring);
    free(d);
}

static Driver12 *new_driver12(void) {
    Driver12 *d = NULL;
    if (posix_memalign((void **)&d, 128, sizeof(*d)))
        return NULL;
    memset(d, 0, sizeof(*d));
    atomic_store(&d->need, UINT64_MAX);
    pthread_mutex_init(&d->lock, NULL);
    pthread_cond_init(&d->work, NULL);
    init_clock12(&d->done);
    if (!(d->ring = malloc(DICTATION12))) {
        free_driver12(d);
        return NULL;
    }
    return d;
}

static void stop_driver12(Driver12 *d) {
    settle_driver12(d, DRAIN_IDLE12);
    pthread_mutex_lock(&d->lock);
    atomic_store(&d->stop, 1);
    pthread_cond_signal(&d->work);
    pthread_mutex_unlock(&d->lock);
}

// A raw dispatchable handle has a dispatch word, but need not have the
// size or type of our wrapper. Inspect only that word before casting.
static inline int wrapped12(VkCommandBuffer cmd) {
    uint64_t first;
    memcpy(&first, cmd, sizeof(first));
    return first == DICTATED12;
}

// Whether the driver gets this call later. If not, `cmd` is what it knows, and
// it has made all of the calls before this one.
static inline Driver12 *dictated12(VkCommandBuffer *cmd) {
    if (!wrapped12(*cmd))
        return NULL;
    const Dictated12 *own = (const Dictated12 *)*cmd;
    *cmd = own->cmd;
    if (!trial_off12(TRIAL_DRIVER12))
        return own->driver;
    settle_driver12(own->driver, DRAIN_TRIAL12);
    return NULL;
}

// The same for a call with arrays, which may be too long.
static inline Driver12 *dictated_long12(VkCommandBuffer *cmd, size_t bytes) {
    Driver12 *d = dictated12(cmd);
    if (!d || bytes <= DICTATION12 / 4)
        return d;
    settle_driver12(d, DRAIN_WHOLE12);
    return NULL;
}

// Gives a command buffer to the driver's thread from now on.
static int disguise12(Driver12 *d, VkCommandBuffer *cmd) {
    if (!d || !*cmd)
        return VK_SUCCESS;
    Dictated12 *own = malloc(sizeof(*own));
    if (!own)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    *own = (Dictated12){.magic = DICTATED12, .cmd = *cmd, .driver = d};
    *cmd = (VkCommandBuffer)own;
    return VK_SUCCESS;
}

static VkCommandBuffer undisguised12(VkCommandBuffer cmd) {
    return cmd && wrapped12(cmd) ? ((const Dictated12 *)cmd)->cmd : cmd;
}

static void drop_disguise12(VkCommandBuffer cmd) {
    if (undisguised12(cmd) != cmd)
        free((void *)cmd);
}

static size_t padded12(size_t n) { return (n + 7) & ~(size_t)7; }

static void *append12(uint8_t **to, const void *from, size_t n) {
    void *at = *to;
    if (n)
        memcpy(at, from, n);
    *to += padded12(n);
    return at;
}

#define DICTATES0(Name)                                                                        \
    static void play_##Name(Driver12 *d, VkCommandBuffer c, const void *from) {                \
        (void)d;                                                                               \
        (void)from;                                                                            \
        vkCmd##Name(c);                                                                        \
    }                                                                                          \
    static inline void dictate_##Name(VkCommandBuffer c) {                                     \
        Driver12 *d = dictated12(&c);                                                          \
        if (d)                                                                                 \
            dictate12(d, c, play_##Name, 0);                                                   \
        else                                                                                   \
            vkCmd##Name(c);                                                                    \
    }
#define DICTATES(Name, FIELDS, PARAMS, VALUES, GIVEN)                                          \
    typedef struct { FIELDS } Name##12;                                                        \
    static void play_##Name(Driver12 *d, VkCommandBuffer cmd, const void *from) {              \
        (void)d;                                                                               \
        const Name##12 *v = from;                                                              \
        vkCmd##Name GIVEN;                                                                     \
    }                                                                                          \
    static inline void dictate_##Name PARAMS {                                                 \
        Driver12 *d = dictated12(&cmd);                                                        \
        Name##12 values = {VALUES}, *v = &values;                                              \
        if (d)                                                                                 \
            *(Name##12 *)dictate12(d, cmd, play_##Name, sizeof(*v)) = values;                  \
        else                                                                                   \
            vkCmd##Name GIVEN;                                                                 \
    }
#define LIST(...) __VA_ARGS__

DICTATES0(EndRenderPass)
DICTATES(WriteTimestamp, VkPipelineStageFlagBits a; VkQueryPool b; uint32_t c;,
         (VkCommandBuffer cmd, VkPipelineStageFlagBits a, VkQueryPool b, uint32_t c), LIST(a, b, c),
         (cmd, v->a, v->b, v->c))
DICTATES(ResetQueryPool, VkQueryPool a; uint32_t b; uint32_t c;,
         (VkCommandBuffer cmd, VkQueryPool a, uint32_t b, uint32_t c), LIST(a, b, c), (cmd, v->a, v->b, v->c))
DICTATES(BeginQuery, VkQueryPool a; uint32_t b; VkQueryControlFlags c;,
         (VkCommandBuffer cmd, VkQueryPool a, uint32_t b, VkQueryControlFlags c), LIST(a, b, c),
         (cmd, v->a, v->b, v->c))
DICTATES(EndQuery, VkQueryPool a; uint32_t b;, (VkCommandBuffer cmd, VkQueryPool a, uint32_t b), LIST(a, b),
         (cmd, v->a, v->b))
DICTATES(CopyQueryPoolResults,
         VkQueryPool a; uint32_t b; uint32_t c; VkBuffer d; VkDeviceSize e; VkDeviceSize f; VkQueryResultFlags g;,
         (VkCommandBuffer cmd, VkQueryPool a, uint32_t b, uint32_t c, VkBuffer d_, VkDeviceSize e, VkDeviceSize f,
          VkQueryResultFlags g),
         LIST(a, b, c, d_, e, f, g), (cmd, v->a, v->b, v->c, v->d, v->e, v->f, v->g))
DICTATES(BindPipeline, VkPipelineBindPoint a; VkPipeline b;,
         (VkCommandBuffer cmd, VkPipelineBindPoint a, VkPipeline b), LIST(a, b), (cmd, v->a, v->b))
DICTATES(BindIndexBuffer, VkBuffer a; VkDeviceSize b; VkIndexType c;,
         (VkCommandBuffer cmd, VkBuffer a, VkDeviceSize b, VkIndexType c), LIST(a, b, c), (cmd, v->a, v->b, v->c))
DICTATES(FillBuffer, VkBuffer a; VkDeviceSize b; VkDeviceSize c; uint32_t d;,
         (VkCommandBuffer cmd, VkBuffer a, VkDeviceSize b, VkDeviceSize c, uint32_t d_), LIST(a, b, c, d_),
         (cmd, v->a, v->b, v->c, v->d))
DICTATES(Draw, uint32_t a; uint32_t b; uint32_t c; uint32_t d;,
         (VkCommandBuffer cmd, uint32_t a, uint32_t b, uint32_t c, uint32_t d_), LIST(a, b, c, d_),
         (cmd, v->a, v->b, v->c, v->d))
DICTATES(DrawIndexed, uint32_t a; uint32_t b; uint32_t c; int32_t d; uint32_t e;,
         (VkCommandBuffer cmd, uint32_t a, uint32_t b, uint32_t c, int32_t d_, uint32_t e), LIST(a, b, c, d_, e),
         (cmd, v->a, v->b, v->c, v->d, v->e))
DICTATES(DrawIndirect, VkBuffer a; VkDeviceSize b; uint32_t c; uint32_t d;,
         (VkCommandBuffer cmd, VkBuffer a, VkDeviceSize b, uint32_t c, uint32_t d_), LIST(a, b, c, d_),
         (cmd, v->a, v->b, v->c, v->d))
DICTATES(DrawIndexedIndirect, VkBuffer a; VkDeviceSize b; uint32_t c; uint32_t d;,
         (VkCommandBuffer cmd, VkBuffer a, VkDeviceSize b, uint32_t c, uint32_t d_), LIST(a, b, c, d_),
         (cmd, v->a, v->b, v->c, v->d))
DICTATES(Dispatch, uint32_t a; uint32_t b; uint32_t c;, (VkCommandBuffer cmd, uint32_t a, uint32_t b, uint32_t c),
         LIST(a, b, c), (cmd, v->a, v->b, v->c))
DICTATES(DispatchIndirect, VkBuffer a; VkDeviceSize b;, (VkCommandBuffer cmd, VkBuffer a, VkDeviceSize b),
         LIST(a, b), (cmd, v->a, v->b))
DICTATES(SetStencilCompareMask, VkStencilFaceFlags a; uint32_t b;,
         (VkCommandBuffer cmd, VkStencilFaceFlags a, uint32_t b), LIST(a, b), (cmd, v->a, v->b))
DICTATES(SetStencilWriteMask, VkStencilFaceFlags a; uint32_t b;,
         (VkCommandBuffer cmd, VkStencilFaceFlags a, uint32_t b), LIST(a, b), (cmd, v->a, v->b))
DICTATES(SetStencilReference, VkStencilFaceFlags a; uint32_t b;,
         (VkCommandBuffer cmd, VkStencilFaceFlags a, uint32_t b), LIST(a, b), (cmd, v->a, v->b))
DICTATES(SetBlendConstants, float a[4];, (VkCommandBuffer cmd, const float a[4]), LIST({a[0], a[1], a[2], a[3]}),
         (cmd, v->a))
#undef DICTATES
#undef DICTATES0
#undef LIST

// Those with arrays keep them behind their other arguments.
typedef struct {
    VkPipelineStageFlags src, dst;
    VkDependencyFlags flags;
    uint32_t memories, buffers, images;
} PipelineBarrier12;

static void play_PipelineBarrier(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const PipelineBarrier12 *v = from;
    const VkMemoryBarrier *m = (const void *)(v + 1);
    const VkBufferMemoryBarrier *b = (const void *)(m + v->memories);
    const VkImageMemoryBarrier *i = (const void *)(b + v->buffers);
    vkCmdPipelineBarrier(c, v->src, v->dst, v->flags, v->memories, m, v->buffers, b, v->images, i);
}

static void dictate_PipelineBarrier(VkCommandBuffer c, VkPipelineStageFlags src, VkPipelineStageFlags dst,
                                    VkDependencyFlags flags, uint32_t nm, const VkMemoryBarrier *m, uint32_t nb,
                                    const VkBufferMemoryBarrier *b, uint32_t ni, const VkImageMemoryBarrier *i) {
    _Static_assert(!(sizeof(PipelineBarrier12) % 8 | sizeof(*m) % 8 | sizeof(*b) % 8), "alignment of the arrays");
    Driver12 *d = dictated_long12(&c, nm * sizeof(*m) + nb * sizeof(*b) + ni * sizeof(*i));
    int plain = d != NULL;
    for (uint32_t k = 0; plain && k < ni; ++k)
        plain = !i[k].pNext;
    if (!plain) {
        settle_driver12(d, DRAIN_WHOLE12);
        vkCmdPipelineBarrier(c, src, dst, flags, nm, m, nb, b, ni, i);
        return;
    }
    PipelineBarrier12 *v =
        dictate12(d, c, play_PipelineBarrier, sizeof(*v) + nm * sizeof(*m) + nb * sizeof(*b) + ni * sizeof(*i));
    *v = (PipelineBarrier12){src, dst, flags, nm, nb, ni};
    uint8_t *to = (uint8_t *)(v + 1);
    append12(&to, m, nm * sizeof(*m));
    append12(&to, b, nb * sizeof(*b));
    append12(&to, i, ni * sizeof(*i));
}

// Copies between images and buffers, which only differ in what is on each side.
typedef struct {
    uint64_t from, to;
    VkImageLayout old, new;
    uint32_t count;
    VkFilter filter;
} Copy12;

#define COPIES12(Name, Region, A, B, PARAMS, ARGS, VALUES, GIVEN)                              \
    static void play_##Name(Driver12 *d, VkCommandBuffer c, const void *source) {              \
        (void)d;                                                                               \
        const Copy12 *v = source;                                                              \
        const Region *r = (const void *)(v + 1);                                               \
        const A a = (A)v->from;                                                                \
        const B b = (B)v->to;                                                                  \
        vkCmd##Name GIVEN;                                                                     \
    }                                                                                          \
    static void dictate_##Name PARAMS {                                                        \
        Driver12 *d = dictated_long12(&c, n * sizeof(*r));                                     \
        if (!d) {                                                                              \
            vkCmd##Name ARGS;                                                                  \
            return;                                                                            \
        }                                                                                      \
        Copy12 *v = dictate12(d, c, play_##Name, sizeof(*v) + n * sizeof(*r));                 \
        *v = (Copy12){.from = (uint64_t)a, .to = (uint64_t)b, .count = n, VALUES};             \
        memcpy(v + 1, r, n * sizeof(*r));                                                      \
    }
#define BOTH_LAYOUTS12 .old = la, .new = lb
#define ONE_LAYOUT12 .old = l
COPIES12(CopyBuffer, VkBufferCopy, VkBuffer, VkBuffer,
         (VkCommandBuffer c, VkBuffer a, VkBuffer b, uint32_t n, const VkBufferCopy *r), (c, a, b, n, r), .old = 0,
         (c, a, b, v->count, r))
COPIES12(CopyBufferToImage, VkBufferImageCopy, VkBuffer, VkImage,
         (VkCommandBuffer c, VkBuffer a, VkImage b, VkImageLayout l, uint32_t n, const VkBufferImageCopy *r),
         (c, a, b, l, n, r), ONE_LAYOUT12, (c, a, b, v->old, v->count, r))
COPIES12(CopyImageToBuffer, VkBufferImageCopy, VkImage, VkBuffer,
         (VkCommandBuffer c, VkImage a, VkImageLayout l, VkBuffer b, uint32_t n, const VkBufferImageCopy *r),
         (c, a, l, b, n, r), ONE_LAYOUT12, (c, a, v->old, b, v->count, r))
COPIES12(CopyImage, VkImageCopy, VkImage, VkImage,
         (VkCommandBuffer c, VkImage a, VkImageLayout la, VkImage b, VkImageLayout lb, uint32_t n,
          const VkImageCopy *r),
         (c, a, la, b, lb, n, r), BOTH_LAYOUTS12, (c, a, v->old, b, v->new, v->count, r))
COPIES12(ResolveImage, VkImageResolve, VkImage, VkImage,
         (VkCommandBuffer c, VkImage a, VkImageLayout la, VkImage b, VkImageLayout lb, uint32_t n,
          const VkImageResolve *r),
         (c, a, la, b, lb, n, r), BOTH_LAYOUTS12, (c, a, v->old, b, v->new, v->count, r))
#define BLIT12 BOTH_LAYOUTS12, .filter = f
COPIES12(BlitImage, VkImageBlit, VkImage, VkImage,
         (VkCommandBuffer c, VkImage a, VkImageLayout la, VkImage b, VkImageLayout lb, uint32_t n,
          const VkImageBlit *r, VkFilter f),
         (c, a, la, b, lb, n, r, f), BLIT12, (c, a, v->old, b, v->new, v->count, r, v->filter))
#undef BLIT12
#undef BOTH_LAYOUTS12
#undef ONE_LAYOUT12
#undef COPIES12

typedef struct {
    VkImage image;
    VkImageLayout layout;
    uint32_t count;
    VkClearValue value;
} Clear12;

#define CLEARS12(Name, Value, field)                                                           \
    static void play_##Name(Driver12 *d, VkCommandBuffer c, const void *from) {                \
        (void)d;                                                                               \
        const Clear12 *v = from;                                                               \
        vkCmd##Name(c, v->image, v->layout, &v->value.field, v->count, (const void *)(v + 1)); \
    }                                                                                          \
    static void dictate_##Name(VkCommandBuffer c, VkImage image, VkImageLayout layout,         \
                               const Value *value, uint32_t n, const VkImageSubresourceRange *r) { \
        Driver12 *d = dictated12(&c);                                                          \
        if (!d) {                                                                              \
            vkCmd##Name(c, image, layout, value, n, r);                                        \
            return;                                                                            \
        }                                                                                      \
        Clear12 *v = dictate12(d, c, play_##Name, sizeof(*v) + n * sizeof(*r));                \
        *v = (Clear12){.image = image, .layout = layout, .count = n, .value.field = *value};   \
        memcpy(v + 1, r, n * sizeof(*r));                                                      \
    }
CLEARS12(ClearColorImage, VkClearColorValue, color)
CLEARS12(ClearDepthStencilImage, VkClearDepthStencilValue, depthStencil)
#undef CLEARS12

typedef struct {
    uint32_t attachments, rects;
} ClearAttachments12;

static void play_ClearAttachments(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const ClearAttachments12 *v = from;
    const VkClearAttachment *a = (const void *)(v + 1);
    vkCmdClearAttachments(c, v->attachments, a, v->rects,
                          (const void *)((const uint8_t *)a + padded12(v->attachments * sizeof(*a))));
}

static void dictate_ClearAttachments(VkCommandBuffer c, uint32_t n, const VkClearAttachment *a, uint32_t rects,
                                     const VkClearRect *r) {
    Driver12 *d = dictated12(&c);
    if (!d) {
        vkCmdClearAttachments(c, n, a, rects, r);
        return;
    }
    ClearAttachments12 *v =
        dictate12(d, c, play_ClearAttachments, sizeof(*v) + padded12(n * sizeof(*a)) + rects * sizeof(*r));
    *v = (ClearAttachments12){n, rects};
    uint8_t *to = (uint8_t *)(v + 1);
    append12(&to, a, n * sizeof(*a));
    append12(&to, r, rects * sizeof(*r));
}

typedef struct {
    VkBuffer buffer;
    VkDeviceSize offset, size;
} UpdateBuffer12;

static void play_UpdateBuffer(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const UpdateBuffer12 *v = from;
    vkCmdUpdateBuffer(c, v->buffer, v->offset, v->size, v + 1);
}

static void dictate_UpdateBuffer(VkCommandBuffer c, VkBuffer b, VkDeviceSize offset, VkDeviceSize n,
                                 const void *data) {
    Driver12 *d = dictated12(&c);
    if (!d) {
        vkCmdUpdateBuffer(c, b, offset, n, data);
        return;
    }
    UpdateBuffer12 *v = dictate12(d, c, play_UpdateBuffer, sizeof(*v) + n);
    *v = (UpdateBuffer12){b, offset, n};
    memcpy(v + 1, data, n);
}

static void forget_push12(VkCommandBuffer c) {
    if (wrapped12(c))
        ((Dictated12 *)c)->push.size = 0;
}

static void play_PushConstants(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const PushConstants12 *v = from;
    vkCmdPushConstants(c, v->layout, v->stages, v->offset, v->size, v + 1);
}

static void dictate_PushConstants(VkCommandBuffer c, VkPipelineLayout layout, VkShaderStageFlags stages,
                                  uint32_t offset, uint32_t n, const void *data) {
    Dictated12 *own = (Dictated12 *)c;
    Driver12 *d = dictated12(&c);
    if (!d) {
        forget_push12((VkCommandBuffer)own);
        vkCmdPushConstants(c, layout, stages, offset, n, data);
        return;
    }
    const PushConstants12 push = {layout, stages, offset, n};
    if (n && n <= sizeof(own->constants) && !trial_off12(TRIAL_PUSH12)) {
        const PushConstants12 *last = &own->push;
        if (last->size == n && last->layout == layout && last->stages == stages && last->offset == offset &&
            !memcmp(own->constants, data, n))
            return;
        own->push = push;
        memcpy(own->constants, data, n);
    } else {
        own->push.size = 0;
    }
    PushConstants12 *v = dictate12(d, c, play_PushConstants, sizeof(*v) + n);
    *v = push;
    memcpy(v + 1, data, n);
}

typedef struct {
    VkPipelineLayout layout;
    VkPipelineBindPoint point;
    uint32_t first, sets, moves;
} BindDescriptorSets12;

static void play_BindDescriptorSets(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const BindDescriptorSets12 *v = from;
    const VkDescriptorSet *sets = (const void *)(v + 1);
    vkCmdBindDescriptorSets(c, v->point, v->layout, v->first, v->sets, sets, v->moves,
                            (const void *)(sets + v->sets));
}

static void dictate_BindDescriptorSets(VkCommandBuffer c, VkPipelineBindPoint point, VkPipelineLayout layout,
                                       uint32_t first, uint32_t n, const VkDescriptorSet *sets, uint32_t moves,
                                       const uint32_t *offsets) {
    Driver12 *d = dictated12(&c);
    if (!d) {
        vkCmdBindDescriptorSets(c, point, layout, first, n, sets, moves, offsets);
        return;
    }
    BindDescriptorSets12 *v =
        dictate12(d, c, play_BindDescriptorSets, sizeof(*v) + n * sizeof(*sets) + moves * sizeof(*offsets));
    *v = (BindDescriptorSets12){layout, point, first, n, moves};
    uint8_t *to = (uint8_t *)(v + 1);
    append12(&to, sets, n * sizeof(*sets));
    append12(&to, offsets, moves * sizeof(*offsets));
}

typedef struct {
    uint32_t first, count;
} Slots12;

#define PLACES12(Name, Item)                                                                   \
    static void play_##Name(Driver12 *d, VkCommandBuffer c, const void *from) {                \
        (void)d;                                                                               \
        const Slots12 *v = from;                                                               \
        vkCmd##Name(c, v->first, v->count, (const void *)(v + 1));                             \
    }                                                                                          \
    static void dictate_##Name(VkCommandBuffer c, uint32_t first, uint32_t n, const Item *items) { \
        Driver12 *d = dictated12(&c);                                                          \
        if (!d) {                                                                              \
            vkCmd##Name(c, first, n, items);                                                   \
            return;                                                                            \
        }                                                                                      \
        Slots12 *v = dictate12(d, c, play_##Name, sizeof(*v) + n * sizeof(*items));            \
        *v = (Slots12){first, n};                                                              \
        memcpy(v + 1, items, n * sizeof(*items));                                              \
    }
PLACES12(SetViewport, VkViewport)
PLACES12(SetScissor, VkRect2D)
#undef PLACES12

static void play_BindVertexBuffers(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const Slots12 *v = from;
    const VkBuffer *buffers = (const void *)(v + 1);
    vkCmdBindVertexBuffers(c, v->first, v->count, buffers, (const void *)(buffers + v->count));
}

static void dictate_BindVertexBuffers(VkCommandBuffer c, uint32_t first, uint32_t n, const VkBuffer *buffers,
                                      const VkDeviceSize *offsets) {
    Driver12 *d = dictated12(&c);
    if (!d) {
        vkCmdBindVertexBuffers(c, first, n, buffers, offsets);
        return;
    }
    Slots12 *v = dictate12(d, c, play_BindVertexBuffers, sizeof(*v) + n * (sizeof(*buffers) + sizeof(*offsets)));
    *v = (Slots12){first, n};
    uint8_t *to = (uint8_t *)(v + 1);
    append12(&to, buffers, n * sizeof(*buffers));
    append12(&to, offsets, n * sizeof(*offsets));
}

// Consecutive bindings with dynamic strides, all with the full buffer range.
// The driver thread gets its own copies, in Vulkan's array order.
typedef struct {
    PFN_vkCmdBindVertexBuffers2EXT call;
    uint32_t first, count;
} Steps12;

static void play_steps12(Driver12 *d, VkCommandBuffer cmd, const void *from) {
    (void)d;
    const Steps12 *s = from;
    const VkBuffer *buffers = (const void *)(s + 1);
    const VkDeviceSize *offsets = (const void *)(buffers + s->count);
    s->call(cmd, s->first, s->count, buffers, offsets, NULL, offsets + s->count);
}

typedef struct {
    PFN_vkCmdBindVertexBuffers2EXT call;
    VkBuffer buffer;
    VkDeviceSize offset, size, stride;
    uint32_t slot;
    int sized, stepped;
} VertexView12;

static void view_vertices12(VkCommandBuffer c, const VertexView12 *v) {
    v->call(c, v->slot, 1, &v->buffer, &v->offset, v->sized ? &v->size : NULL, v->stepped ? &v->stride : NULL);
}

static void play_view_vertices(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    view_vertices12(c, from);
}

// One buffer with its size and its stride, each of them if there is one.
static void bind_vertices12(PFN_vkCmdBindVertexBuffers2EXT call, VkCommandBuffer c, uint32_t slot, VkBuffer buffer,
                            VkDeviceSize offset, const VkDeviceSize *size, const VkDeviceSize *stride) {
    const VertexView12 view = {call, buffer, offset, size ? *size : 0, stride ? *stride : 0,
                               slot, size != NULL, stride != NULL};
    Driver12 *d = dictated12(&c);
    if (d)
        *(VertexView12 *)dictate12(d, c, play_view_vertices, sizeof(view)) = view;
    else
        view_vertices12(c, &view);
}

static void play_ExecuteCommands(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const Slots12 *v = from;
    vkCmdExecuteCommands(c, v->count, (const void *)(v + 1));
}

static void dictate_ExecuteCommands(VkCommandBuffer c, uint32_t n, const VkCommandBuffer *buffers) {
    // Executing secondary command buffers invalidates the primary's state.
    forget_push12(c);
    Driver12 *d = dictated12(&c);
    if (!d) {
        vkCmdExecuteCommands(c, n, buffers);
        return;
    }
    Slots12 *v = dictate12(d, c, play_ExecuteCommands, sizeof(*v) + n * sizeof(*buffers));
    *v = (Slots12){0, n};
    memcpy(v + 1, buffers, n * sizeof(*buffers));
}

typedef struct {
    VkRenderPassBeginInfo info;
    VkSubpassContents contents;
} BeginRenderPass12;

static void play_BeginRenderPass(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const BeginRenderPass12 *v = from;
    VkRenderPassBeginInfo info = v->info;
    info.pClearValues = (const void *)(v + 1);
    vkCmdBeginRenderPass(c, &info, v->contents);
}

static void dictate_BeginRenderPass(VkCommandBuffer c, const VkRenderPassBeginInfo *info,
                                    VkSubpassContents contents) {
    Driver12 *d = dictated12(&c);
    if (!d || info->pNext) {
        settle_driver12(d, DRAIN_WHOLE12);
        vkCmdBeginRenderPass(c, info, contents);
        return;
    }
    const size_t n = info->clearValueCount * sizeof(VkClearValue);
    BeginRenderPass12 *v = dictate12(d, c, play_BeginRenderPass, sizeof(*v) + n);
    *v = (BeginRenderPass12){*info, contents};
    if (n)
        memcpy(v + 1, info->pClearValues, n);
}

typedef struct {
    PFN_vkCmdBeginRenderingKHR call;
    VkRenderingInfoKHR info;
} BeginRendering12;

static void play_BeginRendering(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const BeginRendering12 *v = from;
    VkRenderingInfoKHR info = v->info;
    const VkRenderingAttachmentInfoKHR *a = (const void *)(v + 1);
    info.pColorAttachments = a;
    a += info.colorAttachmentCount;
    if (info.pDepthAttachment)
        info.pDepthAttachment = a++;
    if (info.pStencilAttachment)
        info.pStencilAttachment = a;
    v->call(c, &info);
}

static void begin_rendering12(PFN_vkCmdBeginRenderingKHR call, VkCommandBuffer c, const VkRenderingInfoKHR *info) {
    Driver12 *d = dictated12(&c);
    int plain = d && !info->pNext && !(info->pDepthAttachment && info->pDepthAttachment->pNext) &&
                !(info->pStencilAttachment && info->pStencilAttachment->pNext);
    for (uint32_t i = 0; plain && i < info->colorAttachmentCount; ++i)
        plain = !info->pColorAttachments[i].pNext;
    if (!plain) {
        settle_driver12(d, DRAIN_WHOLE12);
        call(c, info);
        return;
    }
    const size_t one = sizeof(VkRenderingAttachmentInfoKHR);
    BeginRendering12 *v =
        dictate12(d, c, play_BeginRendering,
                  sizeof(*v) + (info->colorAttachmentCount + !!info->pDepthAttachment + !!info->pStencilAttachment) * one);
    *v = (BeginRendering12){call, *info};
    uint8_t *to = (uint8_t *)(v + 1);
    append12(&to, info->pColorAttachments, info->colorAttachmentCount * one);
    append12(&to, info->pDepthAttachment, info->pDepthAttachment ? one : 0);
    append12(&to, info->pStencilAttachment, info->pStencilAttachment ? one : 0);
}

typedef struct {
    PFN_vkCmdEndRenderingKHR call;
} EndRendering12;

static void play_EndRendering(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    ((const EndRendering12 *)from)->call(c);
}

static void end_rendering12(PFN_vkCmdEndRenderingKHR call, VkCommandBuffer c) {
    Driver12 *d = dictated12(&c);
    if (d)
        *(EndRendering12 *)dictate12(d, c, play_EndRendering, sizeof(EndRendering12)) = (EndRendering12){call};
    else
        call(c);
}

// The dynamic states that take one word.
#define STATES12(Name, Pointer, Value)                                                         \
    typedef struct {                                                                           \
        Pointer call;                                                                          \
        Value value;                                                                           \
    } State_##Name;                                                                            \
    static void play_##Name(Driver12 *d, VkCommandBuffer c, const void *from) {                \
        (void)d;                                                                               \
        const State_##Name *v = from;                                                          \
        v->call(c, v->value);                                                                  \
    }                                                                                          \
    static void Name(Pointer call, VkCommandBuffer c, Value value) {                           \
        const State_##Name state = {call, value};                                              \
        Driver12 *d = dictated12(&c);                                                          \
        if (d)                                                                                 \
            *(State_##Name *)dictate12(d, c, play_##Name, sizeof(state)) = state;              \
        else                                                                                   \
            call(c, value);                                                                    \
    }
STATES12(set_cull12, PFN_vkCmdSetCullModeEXT, VkCullModeFlags)
STATES12(set_front12, PFN_vkCmdSetFrontFaceEXT, VkFrontFace)
STATES12(set_topology12, PFN_vkCmdSetPrimitiveTopologyEXT, VkPrimitiveTopology)
STATES12(set_depth_test12, PFN_vkCmdSetDepthTestEnableEXT, VkBool32)
STATES12(set_depth_write12, PFN_vkCmdSetDepthWriteEnableEXT, VkBool32)
STATES12(set_depth_compare12, PFN_vkCmdSetDepthCompareOpEXT, VkCompareOp)
STATES12(set_stencil_test12, PFN_vkCmdSetStencilTestEnableEXT, VkBool32)
#undef STATES12

typedef struct {
    PFN_vkCmdSetStencilOpEXT call;
    VkStencilFaceFlags faces;
    VkStencilOp fail, pass, depth_fail;
    VkCompareOp compare;
} StencilOp12;

static void play_StencilOp(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const StencilOp12 *v = from;
    v->call(c, v->faces, v->fail, v->pass, v->depth_fail, v->compare);
}

static void set_stencil_op12(PFN_vkCmdSetStencilOpEXT call, VkCommandBuffer c, VkStencilFaceFlags faces,
                             VkStencilOp fail, VkStencilOp pass, VkStencilOp depth_fail, VkCompareOp compare) {
    const StencilOp12 state = {call, faces, fail, pass, depth_fail, compare};
    Driver12 *d = dictated12(&c);
    if (d)
        *(StencilOp12 *)dictate12(d, c, play_StencilOp, sizeof(state)) = state;
    else
        play_StencilOp(NULL, c, &state);
}

// What each color target from the first one on may write, all of it or by channel.
typedef struct {
    PFN_vkCmdSetColorWriteEnableEXT enable;
    PFN_vkCmdSetColorWriteMaskEXT mask;
    uint32_t count;
} ColorWrites12;

static void play_ColorWrites(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const ColorWrites12 *v = from;
    if (v->enable)
        v->enable(c, v->count, (const void *)(v + 1));
    else
        v->mask(c, 0, v->count, (const void *)(v + 1));
}

static void dictate_colors12(Driver12 *d, VkCommandBuffer c, ColorWrites12 colors, const uint32_t *values) {
    ColorWrites12 *v = dictate12(d, c, play_ColorWrites, sizeof(*v) + colors.count * sizeof(*values));
    *v = colors;
    memcpy(v + 1, values, colors.count * sizeof(*values));
}

static void set_color_enables12(PFN_vkCmdSetColorWriteEnableEXT call, VkCommandBuffer c, uint32_t n,
                                const VkBool32 *on) {
    Driver12 *d = dictated12(&c);
    if (d)
        dictate_colors12(d, c, (ColorWrites12){.enable = call, .count = n}, on);
    else
        call(c, n, on);
}

static void set_color_masks12(PFN_vkCmdSetColorWriteMaskEXT call, VkCommandBuffer c, uint32_t n,
                              const VkColorComponentFlags *masks) {
    Driver12 *d = dictated12(&c);
    if (d)
        dictate_colors12(d, c, (ColorWrites12){.mask = call, .count = n}, masks);
    else
        call(c, 0, n, masks);
}

typedef struct {
    PFN_vkCmdDrawIndirectCountKHR call;
    VkBuffer args, counter;
    VkDeviceSize offset, count_offset;
    uint32_t rows, stride;
} DrawCount12;

static void play_DrawCount(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d;
    const DrawCount12 *v = from;
    v->call(c, v->args, v->offset, v->counter, v->count_offset, v->rows, v->stride);
}

static void draw_counted12(PFN_vkCmdDrawIndirectCountKHR call, VkCommandBuffer c, VkBuffer args, VkDeviceSize offset,
                           VkBuffer counter, VkDeviceSize count_offset, uint32_t rows, uint32_t stride) {
    const DrawCount12 draw = {call, args, counter, offset, count_offset, rows, stride};
    Driver12 *d = dictated12(&c);
    if (d)
        *(DrawCount12 *)dictate12(d, c, play_DrawCount, sizeof(draw)) = draw;
    else
        play_DrawCount(NULL, c, &draw);
}

typedef struct {
    VkDevice device;
    VkCommandPool pool;
} ResetPool12;

static void play_ResetPool(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)c;
    const ResetPool12 *v = from;
    failed12(d, "vkResetCommandPool", vkResetCommandPool(v->device, v->pool, 0));
}

static int reset_pool12(Driver12 *d, VkDevice device, VkCommandPool pool) {
    if (!d || trial_off12(TRIAL_DRIVER12)) {
        settle_driver12(d, DRAIN_TRIAL12);
        return vkResetCommandPool(device, pool, 0);
    }
    *(ResetPool12 *)dictate12(d, VK_NULL_HANDLE, play_ResetPool, sizeof(ResetPool12)) = (ResetPool12){device, pool};
    return VK_SUCCESS;
}

static void play_BeginCommandBuffer(Driver12 *d, VkCommandBuffer c, const void *from) {
    failed12(d, "vkBeginCommandBuffer", vkBeginCommandBuffer(c, from));
}

static VkResult dictate_BeginCommandBuffer(VkCommandBuffer c, const VkCommandBufferBeginInfo *info) {
    forget_push12(c);
    Driver12 *d = dictated12(&c);
    if (!d || info->pNext || info->pInheritanceInfo) {
        settle_driver12(d, DRAIN_WHOLE12);
        return vkBeginCommandBuffer(c, info);
    }
    *(VkCommandBufferBeginInfo *)dictate12(d, c, play_BeginCommandBuffer, sizeof(*info)) = *info;
    return VK_SUCCESS;
}

static void play_EndCommandBuffer(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)from;
    failed12(d, "vkEndCommandBuffer", vkEndCommandBuffer(c));
}

static VkResult dictate_EndCommandBuffer(VkCommandBuffer c) {
    Driver12 *d = dictated12(&c);
    if (!d)
        return vkEndCommandBuffer(c);
    dictate12(d, c, play_EndCommandBuffer, 0);
    return VK_SUCCESS;
}

// Owned by the batch alongside its timestamp queries. The driver completes
// both writes before publishing its tail. Retirement waits for that position
// even if the fence has already signalled.
typedef struct {
    uint64_t enter, leave;
} SubmitTime12;

static VkResult timed_submit12(VkQueue queue, uint32_t count, const VkSubmitInfo *info, VkFence fence,
                               SubmitTime12 *time) {
    if (!time)
        return vkQueueSubmit(queue, count, info, fence);
    time->enter = driver_clock12(CLOCK_MONOTONIC);
    VkResult rc = vkQueueSubmit(queue, count, info, fence);
    time->leave = driver_clock12(CLOCK_MONOTONIC);
    return rc;
}

// At most one batch, with one semaphore on each side.
typedef struct {
    VkQueue queue;
    VkFence fence;
    VkSemaphore wait, signal;
    VkPipelineStageFlags stages;
    uint32_t batches, buffers;
    SubmitTime12 *time;
} Submit12;

static void play_Submit(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)c;
    const Submit12 *v = from;
    const VkSubmitInfo info = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
        .waitSemaphoreCount = !!v->wait, .pWaitSemaphores = &v->wait, .pWaitDstStageMask = &v->stages,
        .commandBufferCount = v->buffers, .pCommandBuffers = (const void *)(v + 1),
        .signalSemaphoreCount = !!v->signal, .pSignalSemaphores = &v->signal};
    failed12(d, "vkQueueSubmit", timed_submit12(v->queue, v->batches, &info, v->fence, v->time));
    d->breath = 1;
}

// Remembers where the ring ends for this fence. The oldest entry makes room.
static void post12(Driver12 *d, VkFence fence) {
    const uint64_t n = atomic_load_explicit(&d->posted, memory_order_relaxed);
    Post12 *p = &d->posts[n % POSTS12];
    await_driver12(d, atomic_load_explicit(&p->at, memory_order_relaxed), UINT64_MAX, DRAIN_FULL12);
    atomic_store_explicit(&p->fence, (uint64_t)fence, memory_order_relaxed);
    atomic_store_explicit(&p->at, d->write, memory_order_relaxed);
    atomic_store_explicit(&d->posted, n + 1, memory_order_release);
}

// Where the ring ends for the last submission with this fence, zero if the driver
// has it. Any thread may ask that got the fence from the device.
static uint64_t posted12(Driver12 *d, VkFence fence) {
    const uint64_t n = atomic_load_explicit(&d->posted, memory_order_acquire);
    const uint64_t tail = atomic_load_explicit(&d->tail, memory_order_acquire);
    for (uint64_t i = n; i-- && n - i <= POSTS12;) {
        const uint64_t at = atomic_load_explicit(&d->posts[i % POSTS12].at, memory_order_relaxed);
        if (at <= tail)
            return 0;
        if (atomic_load_explicit(&d->posts[i % POSTS12].fence, memory_order_relaxed) == (uint64_t)fence)
            return at;
    }
    return 0;
}

static int submit_timed_queue12(Driver12 *d, VkQueue queue, const VkSubmitInfo *info, VkFence fence,
                                SubmitTime12 *time) {
    if (!d)
        return timed_submit12(queue, !!info, info, fence, time);
    const uint32_t n = info ? info->commandBufferCount : 0;
    const int now = trial_off12(TRIAL_DRIVER12);
    if (now || (info && (info->pNext || info->waitSemaphoreCount > 1 || info->signalSemaphoreCount > 1))) {
        settle_driver12(d, now ? DRAIN_TRIAL12 : DRAIN_WHOLE12);
        VkResult rc = driver_error12(d);
        if (rc || !info)
            return rc ? rc : timed_submit12(queue, 0, NULL, fence, time);
        VkCommandBuffer buffers[n + 1];
        for (uint32_t i = 0; i < n; ++i)
            buffers[i] = undisguised12(info->pCommandBuffers[i]);
        VkSubmitInfo own = *info;
        own.pCommandBuffers = buffers;
        return timed_submit12(queue, 1, &own, fence, time);
    }
    Submit12 *v = dictate12(d, VK_NULL_HANDLE, play_Submit, sizeof(*v) + n * sizeof(VkCommandBuffer));
    *v = (Submit12){.queue = queue, .fence = fence, .batches = !!info, .buffers = n, .time = time};
    if (info && info->waitSemaphoreCount) {
        v->wait = *info->pWaitSemaphores;
        v->stages = *info->pWaitDstStageMask;
    }
    if (info && info->signalSemaphoreCount)
        v->signal = *info->pSignalSemaphores;
    VkCommandBuffer *buffers = (VkCommandBuffer *)(v + 1);
    for (uint32_t i = 0; i < n; ++i)
        buffers[i] = undisguised12(info->pCommandBuffers[i]);
    if (fence)
        post12(d, fence);
    show12(d);
    return driver_error12(d);
}

static int submit_queue12(Driver12 *d, VkQueue queue, const VkSubmitInfo *info, VkFence fence) {
    return submit_timed_queue12(d, queue, info, fence, NULL);
}

// No driver knows a fence before the call that submits it, and that call may go on
// after the fence is signalled. Until the ring is past it, the batch is not done.
static VkResult fence_status12(Driver12 *d, VkDevice device, VkFence fence) {
    if (d) {
        const uint64_t at = posted12(d, fence);
        const VkResult rc = driver_error12(d);
        if (rc || at)
            return rc ? rc : VK_NOT_READY;
    }
    return vkGetFenceStatus(device, fence);
}

static VkResult wait_fence12(Driver12 *d, VkDevice device, VkFence fence, uint64_t limit) {
    if (d) {
        const uint64_t at = posted12(d, fence);
        if (at) {
            const uint64_t start = driver_clock12(CLOCK_MONOTONIC);
            if (!limit || !await_driver12(d, at, limit < UINT64_MAX - start ? start + limit : UINT64_MAX, DRAIN_FENCE12))
                return driver_error12(d) ? driver_error12(d) : VK_TIMEOUT;
            const uint64_t spent = driver_clock12(CLOCK_MONOTONIC) - start;
            limit = limit == UINT64_MAX ? limit : limit > spent ? limit - spent : 0;
        }
        const VkResult rc = driver_error12(d);
        if (rc)
            return rc;
    }
    return vkWaitForFences(device, 1, &fence, VK_TRUE, limit);
}

// Before a fence is reset, destroyed or exported.
static void await_fence12(Driver12 *d, VkFence fence) {
    const uint64_t at = d ? posted12(d, fence) : 0;
    if (at)
        await_driver12(d, at, UINT64_MAX, DRAIN_FENCE12);
}

#define vkBeginCommandBuffer dictate_BeginCommandBuffer
#define vkEndCommandBuffer dictate_EndCommandBuffer
#define vkCmdEndRenderPass dictate_EndRenderPass
#define vkCmdWriteTimestamp dictate_WriteTimestamp
#define vkCmdResetQueryPool dictate_ResetQueryPool
#define vkCmdBeginQuery dictate_BeginQuery
#define vkCmdEndQuery dictate_EndQuery
#define vkCmdCopyQueryPoolResults dictate_CopyQueryPoolResults
#define vkCmdBindPipeline dictate_BindPipeline
#define vkCmdBindIndexBuffer dictate_BindIndexBuffer
#define vkCmdFillBuffer dictate_FillBuffer
#define vkCmdDraw dictate_Draw
#define vkCmdDrawIndexed dictate_DrawIndexed
#define vkCmdDrawIndirect dictate_DrawIndirect
#define vkCmdDrawIndexedIndirect dictate_DrawIndexedIndirect
#define vkCmdDispatch dictate_Dispatch
#define vkCmdDispatchIndirect dictate_DispatchIndirect
#define vkCmdSetStencilCompareMask dictate_SetStencilCompareMask
#define vkCmdSetStencilWriteMask dictate_SetStencilWriteMask
#define vkCmdSetStencilReference dictate_SetStencilReference
#define vkCmdSetBlendConstants dictate_SetBlendConstants
#define vkCmdPipelineBarrier dictate_PipelineBarrier
#define vkCmdCopyBuffer dictate_CopyBuffer
#define vkCmdCopyBufferToImage dictate_CopyBufferToImage
#define vkCmdCopyImageToBuffer dictate_CopyImageToBuffer
#define vkCmdCopyImage dictate_CopyImage
#define vkCmdResolveImage dictate_ResolveImage
#define vkCmdBlitImage dictate_BlitImage
#define vkCmdClearColorImage dictate_ClearColorImage
#define vkCmdClearDepthStencilImage dictate_ClearDepthStencilImage
#define vkCmdClearAttachments dictate_ClearAttachments
#define vkCmdUpdateBuffer dictate_UpdateBuffer
#define vkCmdPushConstants dictate_PushConstants
#define vkCmdBindDescriptorSets dictate_BindDescriptorSets
#define vkCmdSetViewport dictate_SetViewport
#define vkCmdSetScissor dictate_SetScissor
#define vkCmdBindVertexBuffers dictate_BindVertexBuffers
#define vkCmdExecuteCommands dictate_ExecuteCommands
#define vkCmdBeginRenderPass dictate_BeginRenderPass
