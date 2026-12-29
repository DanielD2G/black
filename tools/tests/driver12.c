// Tests native/driver12.h with a Vulkan that only writes down what it is told.
// test_driver12.py compiles and runs it.
#include <assert.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <vulkan/vulkan.h>
#include <unistd.h>

#define CHECK_THAT(what)                                                                       \
    do {                                                                                       \
        if (!(what)) {                                                                         \
            fprintf(stderr, "line %d: %s\n", __LINE__, #what);                                 \
            exit(1);                                                                           \
        }                                                                                      \
    } while (0)

// What the driver got, in order.
static uint8_t heard[1 << 20];
static size_t heard_bytes;
static pthread_t heard_by;
static void hear(const void *data, size_t n) {
    CHECK_THAT(heard_bytes + n <= sizeof(heard));
    if (n)
        memcpy(heard + heard_bytes, data, n);
    heard_bytes += n;
    heard_by = pthread_self();
}
#define WORDS(...)                                                                             \
    do {                                                                                       \
        const uint64_t w[] = {__LINE__, __VA_ARGS__};                                          \
        hear(w, sizeof(w));                                                                    \
    } while (0)
#define W(x) (uint64_t)(x)
#define ARRAY(p, n) hear(p, (n) * sizeof(*(p)))

#define C VkCommandBuffer c
void vkCmdEndRenderPass(C) { WORDS(W(c)); }
void vkCmdWriteTimestamp(C, VkPipelineStageFlagBits a, VkQueryPool b, uint32_t d) { WORDS(W(c), a, W(b), d); }
void vkCmdResetQueryPool(C, VkQueryPool a, uint32_t b, uint32_t d) { WORDS(W(c), W(a), b, d); }
void vkCmdBeginQuery(C, VkQueryPool a, uint32_t b, VkQueryControlFlags d) { WORDS(W(c), W(a), b, d); }
void vkCmdEndQuery(C, VkQueryPool a, uint32_t b) { WORDS(W(c), W(a), b); }
void vkCmdCopyQueryPoolResults(C, VkQueryPool a, uint32_t b, uint32_t n, VkBuffer d, VkDeviceSize e, VkDeviceSize f,
                               VkQueryResultFlags g) { WORDS(W(c), W(a), b, n, W(d), e, f, g); }
void vkCmdBindPipeline(C, VkPipelineBindPoint a, VkPipeline b) { WORDS(W(c), a, W(b)); }
void vkCmdBindIndexBuffer(C, VkBuffer a, VkDeviceSize b, VkIndexType d) { WORDS(W(c), W(a), b, d); }
void vkCmdFillBuffer(C, VkBuffer a, VkDeviceSize b, VkDeviceSize d, uint32_t e) { WORDS(W(c), W(a), b, d, e); }
void vkCmdDraw(C, uint32_t a, uint32_t b, uint32_t d, uint32_t e) { WORDS(W(c), a, b, d, e); }
void vkCmdDrawIndexed(C, uint32_t a, uint32_t b, uint32_t d, int32_t e, uint32_t f) { WORDS(W(c), a, b, d, W(e), f); }
void vkCmdDrawIndirect(C, VkBuffer a, VkDeviceSize b, uint32_t d, uint32_t e) { WORDS(W(c), W(a), b, d, e); }
void vkCmdDrawIndexedIndirect(C, VkBuffer a, VkDeviceSize b, uint32_t d, uint32_t e) { WORDS(W(c), W(a), b, d, e); }
void vkCmdDispatch(C, uint32_t a, uint32_t b, uint32_t d) { WORDS(W(c), a, b, d); }
void vkCmdDispatchIndirect(C, VkBuffer a, VkDeviceSize b) { WORDS(W(c), W(a), b); }
void vkCmdSetStencilCompareMask(C, VkStencilFaceFlags a, uint32_t b) { WORDS(W(c), a, b); }
void vkCmdSetStencilWriteMask(C, VkStencilFaceFlags a, uint32_t b) { WORDS(W(c), a, b); }
void vkCmdSetStencilReference(C, VkStencilFaceFlags a, uint32_t b) { WORDS(W(c), a, b); }
void vkCmdSetBlendConstants(C, const float a[4]) { WORDS(W(c)); ARRAY(a, 4); }
void vkCmdPipelineBarrier(C, VkPipelineStageFlags a, VkPipelineStageFlags b, VkDependencyFlags d, uint32_t nm,
                          const VkMemoryBarrier *m, uint32_t nb, const VkBufferMemoryBarrier *e, uint32_t ni,
                          const VkImageMemoryBarrier *i) {
    WORDS(W(c), a, b, d, nm, nb, ni);
    ARRAY(m, nm); ARRAY(e, nb); ARRAY(i, ni);
}
void vkCmdCopyBuffer(C, VkBuffer a, VkBuffer b, uint32_t n, const VkBufferCopy *r) { WORDS(W(c), W(a), W(b), n); ARRAY(r, n); }
void vkCmdCopyBufferToImage(C, VkBuffer a, VkImage b, VkImageLayout l, uint32_t n, const VkBufferImageCopy *r) {
    WORDS(W(c), W(a), W(b), l, n); ARRAY(r, n); }
void vkCmdCopyImageToBuffer(C, VkImage a, VkImageLayout l, VkBuffer b, uint32_t n, const VkBufferImageCopy *r) {
    WORDS(W(c), W(a), W(b), l, n); ARRAY(r, n); }
void vkCmdCopyImage(C, VkImage a, VkImageLayout l, VkImage b, VkImageLayout m, uint32_t n, const VkImageCopy *r) {
    WORDS(W(c), W(a), l, W(b), m, n); ARRAY(r, n); }
void vkCmdResolveImage(C, VkImage a, VkImageLayout l, VkImage b, VkImageLayout m, uint32_t n, const VkImageResolve *r) {
    WORDS(W(c), W(a), l, W(b), m, n); ARRAY(r, n); }
void vkCmdBlitImage(C, VkImage a, VkImageLayout l, VkImage b, VkImageLayout m, uint32_t n, const VkImageBlit *r, VkFilter f) {
    WORDS(W(c), W(a), l, W(b), m, n, f); ARRAY(r, n); }
void vkCmdClearColorImage(C, VkImage a, VkImageLayout l, const VkClearColorValue *v, uint32_t n,
                          const VkImageSubresourceRange *r) { WORDS(W(c), W(a), l, n); ARRAY(v, 1); ARRAY(r, n); }
void vkCmdClearDepthStencilImage(C, VkImage a, VkImageLayout l, const VkClearDepthStencilValue *v, uint32_t n,
                                 const VkImageSubresourceRange *r) { WORDS(W(c), W(a), l, n); ARRAY(v, 1); ARRAY(r, n); }
void vkCmdClearAttachments(C, uint32_t n, const VkClearAttachment *a, uint32_t m, const VkClearRect *r) {
    WORDS(W(c), n, m); ARRAY(a, n); ARRAY(r, m); }
void vkCmdUpdateBuffer(C, VkBuffer a, VkDeviceSize b, VkDeviceSize n, const void *data) {
    WORDS(W(c), W(a), b, n); hear(data, n); }
void vkCmdPushConstants(C, VkPipelineLayout a, VkShaderStageFlags b, uint32_t d, uint32_t n, const void *data) {
    WORDS(W(c), W(a), b, d, n); hear(data, n); }
void vkCmdBindDescriptorSets(C, VkPipelineBindPoint a, VkPipelineLayout b, uint32_t d, uint32_t n,
                             const VkDescriptorSet *s, uint32_t m, const uint32_t *o) {
    WORDS(W(c), a, W(b), d, n, m); ARRAY(s, n); ARRAY(o, m); }
void vkCmdSetViewport(C, uint32_t a, uint32_t n, const VkViewport *v) { WORDS(W(c), a, n); ARRAY(v, n); }
void vkCmdSetScissor(C, uint32_t a, uint32_t n, const VkRect2D *v) { WORDS(W(c), a, n); ARRAY(v, n); }
void vkCmdBindVertexBuffers(C, uint32_t a, uint32_t n, const VkBuffer *b, const VkDeviceSize *o) {
    WORDS(W(c), a, n); ARRAY(b, n); ARRAY(o, n); }
void vkCmdExecuteCommands(C, uint32_t n, const VkCommandBuffer *b) { WORDS(W(c), n); ARRAY(b, n); }
void vkCmdBeginRenderPass(C, const VkRenderPassBeginInfo *i, VkSubpassContents s) {
    WORDS(W(c), W(i->pNext), W(i->renderPass), W(i->framebuffer), i->renderArea.offset.x, i->renderArea.extent.width,
          i->clearValueCount, s);
    ARRAY(i->pClearValues, i->clearValueCount);
}
static VkResult begin_answer, end_answer, reset_answer;
VkResult vkBeginCommandBuffer(C, const VkCommandBufferBeginInfo *i) { WORDS(W(c), i->flags, !!i->pInheritanceInfo); return begin_answer; }
VkResult vkEndCommandBuffer(C) { WORDS(W(c)); return end_answer; }
// The pools of pools(), whose buffers are gone with them. Another thread may reset those.
enum { BUFFERS = 16 };
typedef struct { uint64_t *buffers[BUFFERS]; unsigned count; atomic_uint resets; } Pool;
static _Atomic(Pool *) pool_kept;
static unsigned pools_open;
VkResult vkResetCommandPool(VkDevice d, VkCommandPool p, VkCommandPoolResetFlags f) {
    if (atomic_load(&pool_kept))
        atomic_fetch_add(&((Pool *)p)->resets, 1);
    else
        WORDS(W(d), W(p), f);
    return reset_answer;
}
VkResult vkCreateCommandPool(VkDevice d, const VkCommandPoolCreateInfo *i, const VkAllocationCallbacks *a, VkCommandPool *out) {
    (void)d, (void)i, (void)a;
    Pool *p = calloc(1, sizeof(*p));
    CHECK_THAT(p);
    ++pools_open;
    atomic_store(&pool_kept, p);
    *out = (VkCommandPool)p;
    return VK_SUCCESS;
}
VkResult vkAllocateCommandBuffers(VkDevice d, const VkCommandBufferAllocateInfo *i, VkCommandBuffer *out) {
    (void)d;
    Pool *p = (Pool *)i->commandPool;
    CHECK_THAT(p->count < BUFFERS && (p->buffers[p->count] = calloc(1, 64)));
    *out = (VkCommandBuffer)p->buffers[p->count++];
    return VK_SUCCESS;
}
void vkDestroyCommandPool(VkDevice d, VkCommandPool pool, const VkAllocationCallbacks *a) {
    (void)d, (void)a;
    Pool *p = (Pool *)pool;
    for (unsigned i = 0; p && i < p->count; ++i)
        free(p->buffers[i]);
    pools_open -= !!p;
    free(p);
}

// Commands known by address.
static void begin_rendering(C, const VkRenderingInfo *i) {
    WORDS(W(c), i->flags, i->renderArea.extent.height, i->layerCount, i->colorAttachmentCount, !!i->pDepthAttachment,
          !!i->pStencilAttachment);
    ARRAY(i->pColorAttachments, i->colorAttachmentCount);
    ARRAY(i->pDepthAttachment, !!i->pDepthAttachment);
    ARRAY(i->pStencilAttachment, !!i->pStencilAttachment);
}
static void end_rendering(C) { WORDS(W(c)); }
static void cull(C, VkCullModeFlags v) { WORDS(W(c), v); }
static void front(C, VkFrontFace v) { WORDS(W(c), v); }
static void topology(C, VkPrimitiveTopology v) { WORDS(W(c), v); }
static void enabled(C, VkBool32 v) { WORDS(W(c), v); }
static void compare(C, VkCompareOp v) { WORDS(W(c), v); }
static void stencil(C, VkStencilFaceFlags a, VkStencilOp b, VkStencilOp d, VkStencilOp e, VkCompareOp f) {
    WORDS(W(c), a, b, d, e, f); }
static void enables(C, uint32_t n, const VkBool32 *v) { WORDS(W(c), n); ARRAY(v, n); }
static void masks(C, uint32_t a, uint32_t n, const VkColorComponentFlags *v) { WORDS(W(c), a, n); ARRAY(v, n); }
static void vertices(C, uint32_t a, uint32_t n, const VkBuffer *b, const VkDeviceSize *o, const VkDeviceSize *s,
                     const VkDeviceSize *t) {
    WORDS(W(c), a, n, !!s, !!t);
    ARRAY(b, n);
    ARRAY(o, n);
    if (s)
        ARRAY(s, n);
    if (t)
        ARRAY(t, n);
}
static void counted(C, VkBuffer a, VkDeviceSize b, VkBuffer d, VkDeviceSize e, uint32_t n, uint32_t s) {
    WORDS(W(c), W(a), b, W(d), e, n, s); }

// The driver may keep a submission for itself for some time.
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t opened = PTHREAD_COND_INITIALIZER;
static int closed;
static VkResult submit_answer;
static atomic_uint status_calls, submits;
enum { FENCES = 4096 };
static atomic_int signalled[FENCES];
VkResult vkQueueSubmit(VkQueue q, uint32_t n, const VkSubmitInfo *i, VkFence f) {
    pthread_mutex_lock(&gate);
    while (closed)
        pthread_cond_wait(&opened, &gate);
    pthread_mutex_unlock(&gate);
    WORDS(W(q), n, W(f));
    if (n) {
        WORDS(i->commandBufferCount, i->waitSemaphoreCount, i->signalSemaphoreCount);
        ARRAY(i->pCommandBuffers, i->commandBufferCount);
        ARRAY(i->pWaitSemaphores, i->waitSemaphoreCount);
        ARRAY(i->pWaitDstStageMask, i->waitSemaphoreCount);
        ARRAY(i->pSignalSemaphores, i->signalSemaphoreCount);
    }
    atomic_fetch_add(&submits, 1);
    if (!submit_answer && W(f) < FENCES)
        atomic_store(&signalled[W(f)], 1);
    return submit_answer;
}
VkResult vkGetFenceStatus(VkDevice d, VkFence f) {
    (void)d;
    atomic_fetch_add(&status_calls, 1);
    return atomic_load(&signalled[W(f)]) ? VK_SUCCESS : VK_NOT_READY;
}
VkResult vkWaitForFences(VkDevice d, uint32_t n, const VkFence *f, VkBool32 all, uint64_t limit) {
    (void)n, (void)all, (void)limit;
    return vkGetFenceStatus(d, *f) ? VK_TIMEOUT : VK_SUCCESS;
}
#undef C

#include "../../native/driver12.h"
#include "../../native/streams12.h"

// What the two files take from vulkan.c.
#define CHECK(x) do { VkResult rc_ = (x); if (rc_ != VK_SUCCESS) return rc_; } while (0)
enum { GATHER12 = 8 };
typedef struct {
    VkCommandPool pool;
    VkCommandBuffer cmds[GATHER12];
    unsigned way, used;
    int shared;
} Commands12;
typedef struct Gpu {
    struct { uint32_t family; } *adapter;
    VkDevice device;
    VkCommandBuffer cmd, spare_cmd11;
    struct { VkCommandBuffer after[2], seeds[2]; } splits11;
    Commands12 commands12;
    struct Cleaner12 *cleaner12;
    Driver12 *driver12;
    struct Meter12 *meter12;
    uint64_t frames, pass_serial12;
} Gpu;
#include "../../native/pools12.h"
#include "../../native/driver_stats12.h"
static void forget_secondaries12(Gpu *g) { (void)g; }

static void *drive(void *d) {
    while (black_drive12(d))
        ;
    return NULL;
}
typedef struct { Driver12 *d; pthread_t thread; } Run;
static Run start(void) {
    Run r = {.d = new_driver12()};
    CHECK_THAT(r.d && !pthread_create(&r.thread, NULL, drive, r.d));
    return r;
}
static void stop(Run r) {
    stop_driver12(r.d);
    pthread_join(r.thread, NULL);
    free_driver12(r.d);
}
static void set_gate(int shut) {
    pthread_mutex_lock(&gate);
    closed = shut;
    pthread_cond_broadcast(&opened);
    pthread_mutex_unlock(&gate);
}
static void rest(long us) { nanosleep(&(struct timespec){0, us * 1000}, NULL); }
static uint64_t now(void) { return driver_clock12(CLOCK_MONOTONIC); }
#define FENCE(n) ((VkFence)(uintptr_t)(n))

// Every kind of call, with arrays of `n`. The caller's memory changes right after each one.
static uint8_t scratch[1 << 17];
static uint32_t salt;
static void *noise(size_t bytes) {
    CHECK_THAT(bytes <= sizeof(scratch));
    for (size_t i = 0; i < bytes; ++i)
        scratch[i] = (uint8_t)(++salt * 2654435761u >> 24);
    return scratch;
}
static uintptr_t handle(void) { return 0x1000 + ++salt; }
#define H(T) ((T)handle())
static void call_all(VkCommandBuffer c, uint32_t n) {
    salt = n * 1000;
    const VkCommandBufferBeginInfo begin = {.flags = 5};
    CHECK_THAT(!vkBeginCommandBuffer(c, &begin));
    vkCmdWriteTimestamp(c, 1, H(VkQueryPool), 3);
    vkCmdResetQueryPool(c, H(VkQueryPool), 4, 5);
    vkCmdBeginQuery(c, H(VkQueryPool), 6, 1);
    vkCmdEndQuery(c, H(VkQueryPool), 7);
    vkCmdCopyQueryPoolResults(c, H(VkQueryPool), 8, 9, H(VkBuffer), 10, 11, 1);
    vkCmdBindPipeline(c, 1, H(VkPipeline));
    vkCmdBindIndexBuffer(c, H(VkBuffer), 12, 1);
    vkCmdFillBuffer(c, H(VkBuffer), 13, 14, 15);
    vkCmdDraw(c, 16, 17, 18, 19);
    vkCmdDrawIndexed(c, 20, 21, 22, -23, 24);
    vkCmdDrawIndirect(c, H(VkBuffer), 25, 26, 27);
    vkCmdDrawIndexedIndirect(c, H(VkBuffer), 28, 29, 30);
    vkCmdDispatch(c, 31, 32, 33);
    vkCmdDispatchIndirect(c, H(VkBuffer), 34);
    vkCmdSetStencilCompareMask(c, 3, 35);
    vkCmdSetStencilWriteMask(c, 3, 36);
    vkCmdSetStencilReference(c, 3, 37);
    vkCmdSetBlendConstants(c, noise(16));
    VkImageMemoryBarrier *images = calloc(n + 1, sizeof(*images));
    for (uint32_t i = 0; i < n; ++i)
        images[i] = (VkImageMemoryBarrier){.image = H(VkImage), .newLayout = i};
    vkCmdPipelineBarrier(c, 1, 2, 3, n, noise(n * sizeof(VkMemoryBarrier)), 0, NULL, n, images);
    vkCmdPipelineBarrier(c, 1, 2, 3, 0, NULL, n, noise(n * sizeof(VkBufferMemoryBarrier)), 0, NULL);
    if (n)
        images[0].pNext = &begin; // The ring cannot copy what it does not know.
    vkCmdPipelineBarrier(c, 1, 2, 3, 0, NULL, 0, NULL, n, images);
    memset(images, 0xee, n * sizeof(*images));
    free(images);
    vkCmdCopyBuffer(c, H(VkBuffer), H(VkBuffer), n, noise(n * sizeof(VkBufferCopy)));
    vkCmdCopyBufferToImage(c, H(VkBuffer), H(VkImage), 7, n, noise(n * sizeof(VkBufferImageCopy)));
    vkCmdCopyImageToBuffer(c, H(VkImage), 6, H(VkBuffer), n, noise(n * sizeof(VkBufferImageCopy)));
    vkCmdCopyImage(c, H(VkImage), 6, H(VkImage), 7, n, noise(n * sizeof(VkImageCopy)));
    vkCmdResolveImage(c, H(VkImage), 6, H(VkImage), 7, n, noise(n * sizeof(VkImageResolve)));
    vkCmdBlitImage(c, H(VkImage), 6, H(VkImage), 7, n, noise(n * sizeof(VkImageBlit)), VK_FILTER_LINEAR);
    vkCmdClearColorImage(c, H(VkImage), 7, &(VkClearColorValue){.uint32 = {1, 2, 3, 4}}, n,
                         noise(n * sizeof(VkImageSubresourceRange)));
    vkCmdClearDepthStencilImage(c, H(VkImage), 7, &(VkClearDepthStencilValue){.5f, 6}, n,
                                noise(n * sizeof(VkImageSubresourceRange)));
    VkClearAttachment clears[8] = {{.aspectMask = 1, .colorAttachment = 2}};
    vkCmdClearAttachments(c, n < 8 ? n : 8, clears, n, noise(n * sizeof(VkClearRect)));
    memset(clears, 0xee, sizeof(clears));
    vkCmdUpdateBuffer(c, H(VkBuffer), 38, 4 * n, noise(4 * n));
    vkCmdPushConstants(c, H(VkPipelineLayout), 1, 4, 4 * (n + 1), noise(4 * (n + 1)));
    VkDescriptorSet *sets = noise(n * 12);
    vkCmdBindDescriptorSets(c, 0, H(VkPipelineLayout), 1, n, sets, n, (uint32_t *)(sets + n));
    vkCmdSetViewport(c, 1, n, noise(n * sizeof(VkViewport)));
    vkCmdSetScissor(c, 1, n, noise(n * sizeof(VkRect2D)));
    VkBuffer *buffers = noise(n * 16);
    vkCmdBindVertexBuffers(c, 2, n, buffers, (VkDeviceSize *)(buffers + n));
    vkCmdExecuteCommands(c, n, noise(n * 8));
    const VkRenderPassBeginInfo pass = {.renderPass = H(VkRenderPass), .framebuffer = H(VkFramebuffer),
        .renderArea = {{-1, 2}, {3, 4}}, .clearValueCount = n, .pClearValues = noise(n * sizeof(VkClearValue))};
    vkCmdBeginRenderPass(c, &pass, 1);
    vkCmdEndRenderPass(c);
    VkRenderingAttachmentInfo a[8] = {{.imageView = H(VkImageView)}, {.imageView = H(VkImageView), .loadOp = 1}};
    for (int way = 0; way < 4; ++way) {
        const VkRenderingInfo info = {.flags = 1, .renderArea = {{0, 0}, {5, 6}}, .layerCount = 2,
            .colorAttachmentCount = n < 8 ? n : 8, .pColorAttachments = a,
            .pDepthAttachment = way & 1 ? &(VkRenderingAttachmentInfo){.imageLayout = 9} : NULL,
            .pStencilAttachment = way & 2 ? &(VkRenderingAttachmentInfo){.imageLayout = 10} : NULL};
        begin_rendering12(begin_rendering, c, &info);
        end_rendering12(end_rendering, c);
    }
    set_cull12(cull, c, 1);
    set_front12(front, c, 1);
    set_topology12(topology, c, 4);
    set_depth_test12(enabled, c, 1);
    set_depth_write12(enabled, c, 0);
    set_depth_compare12(compare, c, 5);
    set_stencil_test12(enabled, c, 1);
    set_stencil_op12(stencil, c, 2, 3, 4, 5, 6);
    set_color_enables12(enables, c, n, noise(4 * n));
    set_color_masks12(masks, c, n, noise(4 * n));
    VkDeviceSize size = 39, stride = 40;
    bind_vertices12(vertices, c, 3, H(VkBuffer), 41, &size, NULL);
    bind_vertices12(vertices, c, 3, H(VkBuffer), 42, NULL, &stride);
    size = stride = 0;
    draw_counted12(counted, c, H(VkBuffer), 43, H(VkBuffer), 44, 45, 46);
    CHECK_THAT(!vkEndCommandBuffer(c));
}

static void submit_all(Driver12 *d, VkCommandBuffer c, uint32_t n) {
    VkSemaphore wait = H(VkSemaphore), signal = H(VkSemaphore);
    VkPipelineStageFlags stage = 64;
    const VkSubmitInfo info = {.commandBufferCount = 1, .pCommandBuffers = &c, .waitSemaphoreCount = n & 1,
        .pWaitSemaphores = &wait, .pWaitDstStageMask = &stage, .signalSemaphoreCount = n >> 1 & 1,
        .pSignalSemaphores = &signal};
    CHECK_THAT(!submit_queue12(d, (VkQueue)7, &info, FENCE(1)));
    CHECK_THAT(!submit_queue12(d, (VkQueue)7, NULL, FENCE(2)));
    CHECK_THAT(!reset_pool12(d, (VkDevice)8, H(VkCommandPool)));
}

// The driver gets the same calls with the ring and without it, also if the way
// changes at any point between two of them.
static atomic_int flipping;
static void *flip(void *mask) {
    for (unsigned i = 0; atomic_load(&flipping); ++i) {
        black_trial12(i % 2 ? *(uint64_t *)mask : 0);
        rest(20);
    }
    return NULL;
}
// Adjacent changes share one command, holes stay untouched. A null binding
// uses offset zero even though the recorder keeps a sentinel in that slot.
static void streams(void) {
    uint64_t plain[4] = {42};
    VkCommandBuffer raw = (VkCommandBuffer)plain, cmd = raw;
    Run r = start();
    CHECK_THAT(!disguise12(r.d, &cmd));
    const uint32_t masks[] = {0, 1, 0x8000, 0xb47c, 0xaaaa, 0xffff};
    for (unsigned dyn = 0; dyn < 2; ++dyn) {
        for (unsigned k = 0; k < sizeof(masks) / sizeof(*masks); ++k) {
            VkBuffer buffers[STREAMS];
            VkDeviceSize offsets[STREAMS], steps[STREAMS];
            uint32_t strides[STREAMS];
            Bound slots[STREAMS];
            for (unsigned i = 0; i < STREAMS; ++i) {
                buffers[i] = i == 4 ? VK_NULL_HANDLE : (VkBuffer)(uintptr_t)(i + 1);
                offsets[i] = buffers[i] ? 13 + 25 * i : 0;
                steps[i] = i * 4;
                strides[i] = steps[i] + 1;
                slots[i] = (Bound){buffers[i], buffers[i] ? offsets[i] : UINT32_MAX};
            }
            heard_bytes = 0;
            for (unsigned i = 0; i < STREAMS;) {
                if (!(masks[k] & (1u << i))) {
                    ++i;
                    continue;
                }
                unsigned first = i++;
                while (i < STREAMS && (masks[k] & (1u << i)))
                    ++i;
                if (dyn)
                    vertices(raw, first, i - first, buffers + first, offsets + first, NULL, steps + first);
                else
                    vkCmdBindVertexBuffers(raw, first, i - first, buffers + first, offsets + first);
            }
            uint8_t expected[2048];
            const size_t bytes = heard_bytes;
            CHECK_THAT(bytes <= sizeof(expected));
            memcpy(expected, heard, bytes);
            heard_bytes = 0;
            bind_streams12(raw, dyn ? vertices : NULL, masks[k], slots, strides);
            CHECK_THAT(heard_bytes == bytes && !memcmp(heard, expected, bytes));
            heard_bytes = 0;
            bind_streams12(cmd, dyn ? vertices : NULL, masks[k], slots, strides);
            memset(slots, 0, sizeof(slots));
            memset(strides, 0, sizeof(strides));
            settle_driver12(r.d, DRAIN_IDLE12);
            CHECK_THAT(heard_bytes == bytes && !memcmp(heard, expected, bytes));
        }
    }
    drop_disguise12(cmd);
    stop(r);
}

static void same_calls(void) {
    uint64_t plain[4] = {42}, off = TRIAL_DRIVER12;
    VkCommandBuffer raw = (VkCommandBuffer)plain;
    static uint8_t expected[sizeof(heard)];
    static const uint32_t lengths[] = {0, 1, 2, 3, 40};
    for (unsigned k = 0; k < 5; ++k) {
        const uint32_t n = lengths[k];
        heard_bytes = 0;
        call_all(raw, n);
        submit_all(NULL, raw, n);
        const size_t bytes = heard_bytes;
        memcpy(expected, heard, bytes);
        for (int way = 0; way < 3; ++way) {
            Run r = start();
            pthread_t other;
            VkCommandBuffer own = raw;
            CHECK_THAT(!disguise12(r.d, &own) && own != raw && undisguised12(own) == raw);
            CHECK_THAT(!((void **)own)[1]); // What a driver that got it would write to.
            black_trial12(way == 1 ? off : 0);
            atomic_store(&flipping, way == 2);
            if (way == 2)
                CHECK_THAT(!pthread_create(&other, NULL, flip, &off));
            for (int again = 0; again < (way == 2 ? 200 : 1); ++again) {
                settle_driver12(r.d, DRAIN_IDLE12);
                heard_bytes = 0;
                call_all(own, n);
                submit_all(r.d, own, n);
                settle_driver12(r.d, DRAIN_IDLE12);
                CHECK_THAT(heard_bytes == bytes && !memcmp(heard, expected, bytes));
                if (way < 2)
                    CHECK_THAT(!pthread_equal(heard_by, pthread_self()) == (way == 0));
            }
            atomic_store(&flipping, 0);
            if (way == 2)
                pthread_join(other, NULL);
            black_trial12(0);
            drop_disguise12(own);
            stop(r);
        }
    }
}

typedef struct { uint32_t number, words; _Atomic uint32_t *good; } Page;
static void play_page(Driver12 *d, VkCommandBuffer c, const void *from) {
    (void)d, (void)c;
    const Page *v = from;
    const uint32_t *words = (const uint32_t *)(v + 1);
    int same = 1;
    for (uint32_t i = 0; i < v->words; ++i)
        same &= words[i] == v->number;
    if (same && atomic_load(v->good) == v->number)
        atomic_fetch_add(v->good, 1);
}

// Calls of every size arrive whole and in order, many times around the ring.
static void in_order(uint32_t calls, uint32_t most) {
    Run r = start();
    _Atomic uint32_t good = 0;
    for (uint32_t i = 0; i < calls; ++i) {
        const uint32_t words = (i * 2654435761u >> 8) % (most + 1);
        Page *v = dictate12(r.d, VK_NULL_HANDLE, play_page, sizeof(*v) + words * 4);
        *v = (Page){i, words, &good};
        for (uint32_t j = 0; j < words; ++j)
            ((uint32_t *)(v + 1))[j] = i;
        if (i % 97 == 0) {
            settle_driver12(r.d, DRAIN_IDLE12);
            CHECK_THAT(atomic_load(&good) == i + 1);
        }
        if (i % 1009 == 0)
            rest(300);
    }
    settle_driver12(r.d, DRAIN_IDLE12);
    CHECK_THAT(atomic_load(&good) == calls);
    stop(r);
}

// Nobody asks the driver for a fence that it does not have yet, a glance does
// not wait and a wait ends in time.
static void fences(void) {
    Run r = start();
    set_gate(1);
    atomic_store(&status_calls, 0);
    for (unsigned i = 0; i < FENCES; ++i)
        atomic_store(&signalled[i], 0);
    SubmitTime12 first = {0}, second = {0};
    CHECK_THAT(!submit_timed_queue12(r.d, (VkQueue)7, NULL, FENCE(3), &first));
    CHECK_THAT(!submit_timed_queue12(r.d, (VkQueue)7, NULL, FENCE(4), &second));
    CHECK_THAT(fence_status12(r.d, NULL, FENCE(3)) == VK_NOT_READY);
    CHECK_THAT(fence_status12(r.d, NULL, FENCE(4)) == VK_NOT_READY);
    uint64_t began = now();
    CHECK_THAT(wait_fence12(r.d, NULL, FENCE(4), 0) == VK_TIMEOUT);
    CHECK_THAT(now() - began < 50000000);
    CHECK_THAT(!atomic_load(&r.d->drains[DRAIN_FENCE12]));
    began = now();
    CHECK_THAT(wait_fence12(r.d, NULL, FENCE(4), 20000) == VK_TIMEOUT);
    CHECK_THAT(wait_fence12(r.d, NULL, FENCE(4), 3000000) == VK_TIMEOUT);
    CHECK_THAT(now() - began >= 3000000);
    CHECK_THAT(atomic_load(&r.d->drains[DRAIN_FENCE12]) == 2);
    CHECK_THAT(!atomic_load(&status_calls));
    // One that it got long ago, and one that nobody submitted.
    atomic_store(&signalled[9], 1);
    CHECK_THAT(!fence_status12(r.d, NULL, FENCE(9)));
    CHECK_THAT(fence_status12(r.d, NULL, FENCE(10)) == VK_NOT_READY);
    uint64_t open = driver_clock12(CLOCK_MONOTONIC);
    set_gate(0);
    CHECK_THAT(!wait_fence12(r.d, NULL, FENCE(4), UINT64_MAX));
    CHECK_THAT(first.enter && first.enter <= first.leave && first.leave >= open);
    CHECK_THAT(first.leave <= second.enter && second.enter <= second.leave);
    SubmitTime12 direct = {0};
    CHECK_THAT(!submit_timed_queue12(NULL, (VkQueue)7, NULL, FENCE(11), &direct));
    CHECK_THAT(direct.enter >= second.leave && direct.leave >= direct.enter);
    CHECK_THAT(!fence_status12(r.d, NULL, FENCE(3)));
    // The same fence again, and more of them than the ring remembers.
    for (unsigned i = 0; i < 3 * POSTS12; ++i) {
        const VkFence f = FENCE(20 + i % 50);
        await_fence12(r.d, f);
        atomic_store(&signalled[20 + i % 50], 0);
        CHECK_THAT(!submit_queue12(r.d, (VkQueue)7, NULL, f));
        if (i % 3 == 0)
            CHECK_THAT(!wait_fence12(r.d, NULL, f, UINT64_MAX));
    }
    stop(r);
}

typedef struct { Driver12 *d; VkFence fence; VkResult rc; } Waiter;
static void *wait_for(void *arg) {
    Waiter *w = arg;
    w->rc = wait_fence12(w->d, NULL, w->fence, UINT64_MAX);
    return NULL;
}

// Whoever waits or asks gets the error of a call that failed, and no call follows it.
static void errors(int which) {
    Run r = start();
    uint64_t plain[4] = {42};
    VkCommandBuffer c = (VkCommandBuffer)plain;
    CHECK_THAT(!disguise12(r.d, &c));
    set_gate(1);
    atomic_store(&signalled[5], 0);
    atomic_store(&signalled[6], 0);
    CHECK_THAT(!submit_queue12(r.d, (VkQueue)7, NULL, FENCE(5)));
    submit_answer = which == 0 ? VK_ERROR_DEVICE_LOST : VK_SUCCESS;
    begin_answer = which == 1 ? VK_ERROR_OUT_OF_HOST_MEMORY : VK_SUCCESS;
    end_answer = which == 2 ? VK_ERROR_OUT_OF_DEVICE_MEMORY : VK_SUCCESS;
    reset_answer = which == 3 ? VK_ERROR_OUT_OF_DEVICE_MEMORY : VK_SUCCESS;
    const VkResult expected[] = {submit_answer, begin_answer, end_answer, reset_answer};
    CHECK_THAT(!reset_pool12(r.d, NULL, H(VkCommandPool)));
    CHECK_THAT(!vkBeginCommandBuffer(c, &(VkCommandBufferBeginInfo){.flags = 1}));
    CHECK_THAT(!vkEndCommandBuffer(c));
    const VkSubmitInfo info = {.commandBufferCount = 1, .pCommandBuffers = &c};
    CHECK_THAT(!submit_queue12(r.d, (VkQueue)7, &info, FENCE(6)));
    Waiter waiters[4];
    pthread_t threads[4];
    for (unsigned i = 0; i < 4; ++i) {
        waiters[i] = (Waiter){r.d, FENCE(6), 1234};
        CHECK_THAT(!pthread_create(&threads[i], NULL, wait_for, &waiters[i]));
    }
    rest(2000);
    const unsigned before = atomic_load(&submits);
    set_gate(0);
    for (unsigned i = 0; i < 4; ++i) {
        pthread_join(threads[i], NULL);
        CHECK_THAT(waiters[i].rc == expected[which]);
    }
    CHECK_THAT(atomic_load(&submits) == before + 1);
    CHECK_THAT(fence_status12(r.d, NULL, FENCE(6)) == expected[which]);
    CHECK_THAT(wait_fence12(r.d, NULL, FENCE(6), 0) == expected[which]);
    const unsigned after = atomic_load(&submits);
    CHECK_THAT(submit_queue12(r.d, (VkQueue)7, &info, FENCE(7)) == expected[which]);
    black_trial12(TRIAL_DRIVER12);
    CHECK_THAT(submit_queue12(r.d, (VkQueue)7, &info, FENCE(7)) == expected[which]);
    black_trial12(0);
    CHECK_THAT(fence_status12(r.d, NULL, FENCE(7)) == expected[which]);
    CHECK_THAT(atomic_load(&submits) == after);
    submit_answer = begin_answer = end_answer = reset_answer = VK_SUCCESS;
    drop_disguise12(c);
    stop(r);
}

// A thread without the device waits for fences while the device goes on.
typedef struct { Driver12 *d; _Atomic uint64_t fence; atomic_uint waited; } Shared;
static void *wait_along(void *arg) {
    Shared *s = arg;
    for (uint64_t last = 0, f; (f = atomic_load(&s->fence)) != UINT64_MAX;)
        if (f != last) {
            CHECK_THAT(!wait_fence12(s->d, NULL, FENCE(f), UINT64_MAX));
            last = f;
            atomic_fetch_add(&s->waited, 1);
        }
    return NULL;
}
static void along(void) {
    Run r = start();
    Shared s = {.d = r.d, .fence = 200};
    uint64_t plain[4] = {42};
    VkCommandBuffer c = (VkCommandBuffer)plain;
    CHECK_THAT(!disguise12(r.d, &c));
    pthread_t thread;
    atomic_store(&signalled[200], 1);
    CHECK_THAT(!pthread_create(&thread, NULL, wait_along, &s));
    for (unsigned i = 0; i < 3000; ++i) {
        if (i % 100 == 0) {
            settle_driver12(r.d, DRAIN_IDLE12);
            heard_bytes = 0;
        }
        for (unsigned j = 0; j < i % 50; ++j)
            vkCmdDraw(c, j, 1, 0, 0);
        CHECK_THAT(!submit_queue12(r.d, (VkQueue)7, NULL, FENCE(201 + i)));
        atomic_store(&s.fence, 201 + i);
    }
    settle_driver12(r.d, DRAIN_IDLE12);
    atomic_store(&s.fence, UINT64_MAX);
    pthread_join(thread, NULL);
    CHECK_THAT(atomic_load(&s.waited));
    drop_disguise12(c);
    stop(r);
}

// Each way to recycle pools, with the driver's thread and without it, until all are gone.
static void pools(int with) {
    Run r = with ? start() : (Run){0};
    struct { uint32_t family; } adapter = {0};
    Gpu g = {.driver12 = r.d, .adapter = (void *)&adapter};
    CHECK_THAT(!open_pool12(&g, pool_way12(), &g.commands12));
    for (unsigned i = 0; i < 2 * POOL_WAYS12 * 40; ++i) {
        black_trial12((uint64_t)(1 + i / 40 % POOL_WAYS12) << 32);
        CHECK_THAT(!renew_commands12(&g) && g.cmd == g.commands12.cmds[g.commands12.used]);
        VkCommandBuffer other;
        if (i % 7 == 0)
            CHECK_THAT(!batch_buffer12(&g, VK_COMMAND_BUFFER_LEVEL_SECONDARY, &other));
        CHECK_THAT((undisguised12(g.cmd) != g.cmd) == with);
        CHECK_THAT(!vkBeginCommandBuffer(g.cmd, &(VkCommandBufferBeginInfo){.flags = 1}));
        CHECK_THAT(!vkEndCommandBuffer(g.cmd));
        settle_driver12(r.d, DRAIN_IDLE12);
        heard_bytes = 0;
    }
    black_trial12(0);
    stop_cleaner12(&g);
    close_pool12(g.device, &g.commands12);
    CHECK_THAT(!pools_open);
    atomic_store(&pool_kept, NULL);
    if (with)
        stop(r);
}

// Another thread that waits is not a wait of the one that records.
static void whose_wait(void) {
    Run r = start();
    Gpu g = {.driver12 = r.d, .meter12 = calloc(1, sizeof(Meter12))};
    CHECK_THAT(g.meter12);
    meter_frame12(&g);
    settle_driver12(r.d, DRAIN_IDLE12);
    set_gate(1);
    atomic_store(&signalled[8], 0);
    CHECK_THAT(!submit_queue12(r.d, (VkQueue)7, NULL, FENCE(8)));
    Waiter w = {r.d, FENCE(8), 1234};
    pthread_t thread;
    CHECK_THAT(!pthread_create(&thread, NULL, wait_for, &w));
    CHECK_THAT(wait_fence12(r.d, NULL, FENCE(8), 3000000) == VK_TIMEOUT);
    set_gate(0);
    pthread_join(thread, NULL);
    CHECK_THAT(!w.rc && atomic_load(&r.d->drains[DRAIN_FENCE12]) == 1);
    CHECK_THAT(atomic_load(&r.d->drain_ns[DRAIN_FENCE12]) >= 3000000);
    free(g.meter12);
    stop(r);
}

// A line covers 60 frames of one choice, and what follows a change is in none.
static void statistics(void) {
    char path[] = "/tmp/driver12.XXXXXX", line[1024];
    const int file = mkstemp(path), before = dup(2);
    CHECK_THAT(file >= 0 && dup2(file, 2) == 2);
    setenv("BLACK_LOAD_STATS", "1", 1);
    Run r = start();
    Gpu g = {.driver12 = r.d};
    uint64_t plain[4] = {42};
    VkCommandBuffer c = (VkCommandBuffer)plain;
    CHECK_THAT(!disguise12(r.d, &c));
    start_meter12(&g);
    for (unsigned i = 0; i < 400; ++i) {
        if (i == 150)
            black_trial12(TRIAL_DRIVER12);
        settle_driver12(r.d, DRAIN_IDLE12);
        heard_bytes = 0;
        for (unsigned j = 0; j < 5; ++j)
            vkCmdDraw(c, 1, 1, 0, 0);
        g.pass_serial12 += 3;
        ++g.frames;
        if (i >= 150)
            settle_driver12(r.d, DRAIN_QUERY12);
        meter_frame12(&g);
    }
    black_trial12(0);
    drop_disguise12(c);
    free(g.meter12);
    stop(r);
    unsetenv("BLACK_LOAD_STATS");
    fflush(stderr);
    dup2(before, 2);
    FILE *f = fopen(path, "r");
    unsigned on = 0, off = 0;
    while (fgets(line, sizeof(line), f)) {
        CHECK_THAT(!strncmp(line, "compat driver12 frame=", 22) && strstr(line, " n=60 ") && strstr(line, " passes=3.0"));
        // The five draws and the clock of the thread, and none when the driver gets them at once.
        if (strstr(line, " ring=1 off=0 "))
            on += strstr(line, " calls=6.0 ") != NULL;
        else if (strstr(line, " ring=0 off=0x4000000000 "))
            off += strstr(line, " calls=0.0 ") && strstr(line, " bytes=0 ");
    }
    fclose(f);
    close(file);
    close(before);
    unlink(path);
    CHECK_THAT(on == 2 && off == 4);
}

// Hold the driver inside export even after the submission fence signals.
typedef struct {
    unsigned sent;
    int result;
} BlackPresenter;
typedef struct {
    uint64_t submitted;
    int fd;
} LatencySample;
static int black_present_submit_policy(BlackPresenter *p, unsigned slot, int fd,
                                       unsigned interval, unsigned flags) {
    CHECK_THAT(slot == 3 && interval == 1 && flags == 0x200);
    CHECK_THAT(fd >= 0 && fcntl(fd, F_GETFD) >= 0);
    ++p->sent;
    return p->result;
}
#include "../../android/forward12.h"

static int source_fd, exported_fd;
static VkResult export_result;
static atomic_int exporting;
static VkResult get_semaphore(VkDevice device, const VkSemaphoreGetFdInfoKHR *info, int *out) {
    CHECK_THAT(!device && info->semaphore == (VkSemaphore)77);
    CHECK_THAT(info->handleType == VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT);
    atomic_store(&exporting, 1);
    pthread_mutex_lock(&gate);
    while (closed)
        pthread_cond_wait(&opened, &gate);
    pthread_mutex_unlock(&gate);
    if (export_result)
        return export_result;
    *out = exported_fd = dup(source_fd);
    CHECK_THAT(*out >= 0);
    return VK_SUCCESS;
}

static void forwarded_frames(void) {
    Run r = start();
    Forward12 frame = {.acquire = -1};
    BlackPresenter presenter = {0};
    LatencySample sample = {.fd = -1};
    int fds[2];
    CHECK_THAT(!pipe(fds));
    source_fd = fds[0];
    // A signalled fence alone cannot release the semaphore during export.
    atomic_store(&signalled[13], 1);
    set_gate(1);
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(13));
    CHECK_THAT(frame.queued);
    CHECK_THAT(!forward_send12(r.d, &frame, &presenter, 3, 1, 0x200, &sample));
    while (!atomic_load(&exporting))
        rest(20);
    CHECK_THAT(!frame.queued && frame.sent && !presenter.sent);
    CHECK_THAT(fence_status12(r.d, NULL, FENCE(13)) == VK_NOT_READY);
    set_gate(0);
    CHECK_THAT(!finish_send12(r.d, &frame) && !frame.sent && presenter.sent == 1);
    CHECK_THAT(!fence_status12(r.d, NULL, FENCE(13)));
    CHECK_THAT(frame.acquire == -1 && sample.submitted && sample.fd == exported_fd);
    CHECK_THAT(!close(sample.fd));
    // A second export withdraws the first one. An unmeasured send closes its FD.
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(13));
    settle_driver12(r.d, DRAIN_IDLE12);
    int withdrawn = frame.acquire;
    CHECK_THAT(withdrawn >= 0);
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(14));
    CHECK_THAT(!forward_send12(r.d, &frame, &presenter, 3, 1, 0x200, NULL));
    CHECK_THAT(!finish_send12(r.d, &frame) && presenter.sent == 2 && frame.acquire == -1);
    CHECK_THAT(fcntl(withdrawn, F_GETFD) < 0 && fcntl(exported_fd, F_GETFD) < 0);
    // Feedback for one slot can proceed while the next export is stalled.
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(13));
    CHECK_THAT(!forward_send12(r.d, &frame, &presenter, 3, 1, 0x200, NULL));
    uint64_t earlier = frame.sent;
    settle_driver12(r.d, DRAIN_IDLE12);
    set_gate(1);
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(14));
    CHECK_THAT(!forward_send12(r.d, &frame, &presenter, 3, 1, 0x200, NULL));
    CHECK_THAT(!finish_through12(r.d, &frame, earlier));
    CHECK_THAT(frame.sent > earlier && presenter.sent == 3);
    set_gate(0);
    CHECK_THAT(!finish_send12(r.d, &frame) && presenter.sent == 4);
    // Failures on either side of the handoff reach the recording thread.
    presenter.result = -5;
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(15));
    forward_send12(r.d, &frame, &presenter, 3, 1, 0x200, NULL);
    CHECK_THAT(finish_send12(r.d, &frame) == -5 && presenter.sent == 5 && frame.acquire == -1);
    stop(r);
    r = start();
    export_result = VK_ERROR_DEVICE_LOST;
    forward_export12(r.d, &frame, get_semaphore, NULL, (VkSemaphore)77, FENCE(16));
    forward_send12(r.d, &frame, &presenter, 3, 1, 0x200, NULL);
    CHECK_THAT(finish_send12(r.d, &frame) == VK_ERROR_DEVICE_LOST && presenter.sent == 5);
    CHECK_THAT(frame.acquire == -1);
    stop(r);
    close(fds[0]);
    close(fds[1]);
}

// A raw driver object only has to expose its dispatch word.
static void raw_handle(void) {
    uint64_t word = 42;
    VkCommandBuffer raw = (VkCommandBuffer)&word, c = raw;
    CHECK_THAT(!dictated12(&c) && c == raw);
    CHECK_THAT(undisguised12(c) == raw);
    forget_push12(c);
    CHECK_THAT(word == 42);
}

int main(int count, char **args) {
    (void)args;
    raw_handle();
    streams();
    same_calls();
    in_order(count > 1 ? 20000 : 200000, 40);
    in_order(count > 1 ? 1000 : 3000, 16384);
    fences();
    forwarded_frames();
    for (int i = 0; i < 4; ++i)
        errors(i);
    along();
    pools(0);
    pools(1);
    whose_wait();
    statistics();
    puts("driver ok");
    return 0;
}
