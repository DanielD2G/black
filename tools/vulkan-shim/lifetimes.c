// Finds a call of the Vulkan of the Mac that names something already destroyed, and a
// command pool that two threads use at once. Nothing is really destroyed, so no handle
// comes back, and the thread `black-driver` is slowed down to be late. It does not look
// into descriptor sets. Each finding is a line that begins with `lifetimes:`.
//   clang -dynamiclib -O2 -undefined dynamic_lookup -idirafter $VULKAN_HEADERS -o target/lifetimes.dylib tools/vulkan-shim/lifetimes.c
//   BLACK_TEST_SWITCHES="DYLD_INSERT_LIBRARIES=target/lifetimes.dylib BLACK_DRIVER12=1" tools/mac-probes NAME
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

#define SWAP(name) \
    __attribute__((used)) static const struct { const void *a, *b; } swap_##name \
        __attribute__((section("__DATA,__interpose"))) = {(const void *)my_##name, (const void *)name}

// What an object needs besides itself: the pool of a buffer, the image of a view.
typedef struct {
    uint64_t handle, needs[9];
    int dead, count;
    pthread_t user;
    int users;
} Thing;
enum { THINGS = 1 << 18, FINDINGS = 40 };
static Thing things[THINGS];
static pthread_mutex_t lane = PTHREAD_MUTEX_INITIALIZER;
static atomic_ullong late, looked;
static atomic_int findings;

static void say(const char *what, const char *call, uint64_t handle) {
    if (atomic_fetch_add(&findings, 1) < FINDINGS)
        fprintf(stderr, "lifetimes: %s names %s %#llx\n", call, what, (unsigned long long)handle);
}
static Thing *find(uint64_t handle) {
    size_t i = (handle * 0x9e3779b97f4a7c15u) >> 46;
    for (size_t n = 0; n < THINGS; ++n, i = (i + 1) % THINGS)
        if (things[i].handle == handle || !things[i].handle)
            return &things[i];
    fputs("lifetimes: no room\n", stderr);
    abort();
}
static void born(uint64_t handle, uint32_t n, const uint64_t *needs) {
    if (!handle)
        return;
    pthread_mutex_lock(&lane);
    Thing *t = find(handle);
    *t = (Thing){.handle = handle, .count = n < 9 ? (int)n : 9};
    memcpy(t->needs, needs, (size_t)t->count * sizeof(*needs));
    pthread_mutex_unlock(&lane);
}
static void died(uint64_t handle) {
    pthread_mutex_lock(&lane);
    if (handle) {
        Thing *t = find(handle);
        t->handle = handle;
        t->dead = 1;
    }
    pthread_mutex_unlock(&lane);
}
static void look_at(const char *call, uint64_t handle, int depth) {
    if (!handle)
        return;
    const Thing *t = find(handle);
    if (!t->handle)
        return;
    if (t->dead)
        say(depth ? "something made of a dead" : "a dead", call, handle);
    for (int i = 0; depth < 3 && i < t->count; ++i)
        look_at(call, t->needs[i], depth + 1);
}
static void look(const char *call, uint64_t handle) {
    pthread_mutex_lock(&lane);
    look_at(call, handle, 0);
    pthread_mutex_unlock(&lane);
    atomic_fetch_add_explicit(&looked, 1, memory_order_relaxed);
}
static int driver(void) {
    static _Thread_local int is;
    if (!is) {
        char name[32] = "";
        pthread_getname_np(pthread_self(), name, sizeof(name));
        is = strcmp(name, "black-driver") ? 1 : 2;
    }
    return is == 2;
}
static void dawdle(unsigned us, unsigned every) {
    if (driver() && atomic_fetch_add(&late, 1) % every == 0)
        usleep(us);
}
// A command buffer stands for its pool, which only one thread may use at a time.
static void use(const char *call, uint64_t handle, int pool, int by) {
    pthread_mutex_lock(&lane);
    Thing *t = find(handle);
    if (!pool)
        look_at(call, handle, 0), t = t->handle && t->count ? find(t->needs[0]) : NULL;
    if (t && t->handle) {
        if (by > 0 && t->users && !pthread_equal(t->user, pthread_self()))
            say("a busy pool", call, t->handle);
        if (by > 0)
            t->user = pthread_self();
        t->users += by;
    }
    pthread_mutex_unlock(&lane);
}
#define IN(cmd) (use(__func__ + 3, (uint64_t)(cmd), 0, 1), dawdle(100, 32))
#define OUT(cmd) use(__func__ + 3, (uint64_t)(cmd), 0, -1)
#define LOOK(handle) look(__func__ + 3, (uint64_t)(handle))
#define COMMAND(name, PARAMS, GIVEN, LOOKS) \
    static void my_##name PARAMS { IN(c); LOOKS; name GIVEN; OUT(c); } SWAP(name)

#define MAKES(name, Info, Type, NEEDS) \
    static VkResult my_##name(VkDevice d, const Info *i, const VkAllocationCallbacks *a, Type *out) { \
        const VkResult rc = name(d, i, a, out); \
        if (!rc) { NEEDS; } \
        return rc; \
    } SWAP(name)
#define PLAIN born((uint64_t)*out, 0, NULL)
#define ENDS(name, Type) \
    static void my_##name(VkDevice d, Type x, const VkAllocationCallbacks *a) { \
        (void)d; (void)a; \
        died((uint64_t)x); \
    } SWAP(name)
MAKES(vkCreateBuffer, VkBufferCreateInfo, VkBuffer, PLAIN);
MAKES(vkCreateImage, VkImageCreateInfo, VkImage, PLAIN);
MAKES(vkCreateImageView, VkImageViewCreateInfo, VkImageView, born((uint64_t)*out, 1, (const uint64_t *)&i->image));
MAKES(vkCreateFence, VkFenceCreateInfo, VkFence, PLAIN);
MAKES(vkCreateSemaphore, VkSemaphoreCreateInfo, VkSemaphore, PLAIN);
MAKES(vkCreateQueryPool, VkQueryPoolCreateInfo, VkQueryPool, PLAIN);
MAKES(vkCreateRenderPass, VkRenderPassCreateInfo, VkRenderPass, PLAIN);
MAKES(vkCreatePipelineLayout, VkPipelineLayoutCreateInfo, VkPipelineLayout, PLAIN);
MAKES(vkCreateCommandPool, VkCommandPoolCreateInfo, VkCommandPool, PLAIN);
MAKES(vkCreateDescriptorPool, VkDescriptorPoolCreateInfo, VkDescriptorPool, PLAIN);
MAKES(vkCreateFramebuffer, VkFramebufferCreateInfo, VkFramebuffer,
      born((uint64_t)*out, i->flags & VK_FRAMEBUFFER_CREATE_IMAGELESS_BIT ? 0 : i->attachmentCount,
           (const uint64_t *)i->pAttachments));
ENDS(vkDestroyBuffer, VkBuffer);
ENDS(vkDestroyImage, VkImage);
ENDS(vkDestroyImageView, VkImageView);
ENDS(vkDestroyFence, VkFence);
ENDS(vkDestroySemaphore, VkSemaphore);
ENDS(vkDestroyQueryPool, VkQueryPool);
ENDS(vkDestroyRenderPass, VkRenderPass);
ENDS(vkDestroyPipelineLayout, VkPipelineLayout);
ENDS(vkDestroyCommandPool, VkCommandPool);
ENDS(vkDestroyDescriptorPool, VkDescriptorPool);
ENDS(vkDestroyFramebuffer, VkFramebuffer);
ENDS(vkDestroyPipeline, VkPipeline);
static void my_vkFreeMemory(VkDevice d, VkDeviceMemory m, const VkAllocationCallbacks *a) { (void)d, (void)m, (void)a; }
SWAP(vkFreeMemory);
// Everything is still there, so the device cannot go either.
static void my_vkDestroyDevice(VkDevice d, const VkAllocationCallbacks *a) {
    (void)d, (void)a;
    fprintf(stderr, "lifetimes end: %d findings, looked at %llu handles, %llu calls of the driver's thread\n",
            atomic_load(&findings), atomic_load(&looked), atomic_load(&late));
}
SWAP(vkDestroyDevice);

static VkResult my_vkAllocateCommandBuffers(VkDevice d, const VkCommandBufferAllocateInfo *i, VkCommandBuffer *out) {
    const VkResult rc = vkAllocateCommandBuffers(d, i, out);
    for (uint32_t n = 0; !rc && n < i->commandBufferCount; ++n)
        born((uint64_t)out[n], 1, (const uint64_t *)&i->commandPool);
    return rc;
}
SWAP(vkAllocateCommandBuffers);
static VkResult my_vkAllocateDescriptorSets(VkDevice d, const VkDescriptorSetAllocateInfo *i, VkDescriptorSet *out) {
    const VkResult rc = vkAllocateDescriptorSets(d, i, out);
    for (uint32_t n = 0; !rc && n < i->descriptorSetCount; ++n)
        born((uint64_t)out[n], 1, (const uint64_t *)&i->descriptorPool);
    return rc;
}
SWAP(vkAllocateDescriptorSets);
// Its sets are dead until somebody gets the same handle again.
static VkResult my_vkResetDescriptorPool(VkDevice d, VkDescriptorPool p, VkDescriptorPoolResetFlags f) {
    pthread_mutex_lock(&lane);
    for (size_t i = 0; i < THINGS; ++i)
        if (things[i].count == 1 && things[i].needs[0] == (uint64_t)p)
            things[i].dead = 1;
    pthread_mutex_unlock(&lane);
    return vkResetDescriptorPool(d, p, f);
}
SWAP(vkResetDescriptorPool);
static VkResult my_vkResetCommandPool(VkDevice d, VkCommandPool p, VkCommandPoolResetFlags f) {
    LOOK(p);
    use(__func__ + 3, (uint64_t)p, 1, 1);
    dawdle(200, 1);
    const VkResult rc = vkResetCommandPool(d, p, f);
    use(__func__ + 3, (uint64_t)p, 1, -1);
    return rc;
}
SWAP(vkResetCommandPool);
static VkResult my_vkResetFences(VkDevice d, uint32_t n, const VkFence *f) {
    for (uint32_t i = 0; i < n; ++i)
        LOOK(f[i]);
    return vkResetFences(d, n, f);
}
SWAP(vkResetFences);
static VkResult my_vkBeginCommandBuffer(VkCommandBuffer c, const VkCommandBufferBeginInfo *i) {
    IN(c);
    const VkResult rc = vkBeginCommandBuffer(c, i);
    OUT(c);
    return rc;
}
SWAP(vkBeginCommandBuffer);
static VkResult my_vkEndCommandBuffer(VkCommandBuffer c) {
    IN(c);
    const VkResult rc = vkEndCommandBuffer(c);
    OUT(c);
    return rc;
}
SWAP(vkEndCommandBuffer);
static VkResult my_vkQueueSubmit(VkQueue q, uint32_t n, const VkSubmitInfo *s, VkFence f) {
    LOOK(f);
    for (uint32_t i = 0; i < n; ++i) {
        for (uint32_t j = 0; j < s[i].commandBufferCount; ++j)
            LOOK(s[i].pCommandBuffers[j]);
        for (uint32_t j = 0; j < s[i].waitSemaphoreCount; ++j)
            LOOK(s[i].pWaitSemaphores[j]);
        for (uint32_t j = 0; j < s[i].signalSemaphoreCount; ++j)
            LOOK(s[i].pSignalSemaphores[j]);
    }
    dawdle(1500, 1);
    return vkQueueSubmit(q, n, s, f);
}
SWAP(vkQueueSubmit);

COMMAND(vkCmdBindPipeline, (VkCommandBuffer c, VkPipelineBindPoint p, VkPipeline x), (c, p, x), LOOK(x));
COMMAND(vkCmdBindIndexBuffer, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkIndexType t), (c, b, o, t), LOOK(b));
COMMAND(vkCmdFillBuffer, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkDeviceSize n, uint32_t v), (c, b, o, n, v),
        LOOK(b));
COMMAND(vkCmdUpdateBuffer, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkDeviceSize n, const void *v),
        (c, b, o, n, v), LOOK(b));
COMMAND(vkCmdDraw, (VkCommandBuffer c, uint32_t n, uint32_t i, uint32_t f, uint32_t b), (c, n, i, f, b), (void)0);
COMMAND(vkCmdDrawIndexed, (VkCommandBuffer c, uint32_t n, uint32_t i, uint32_t f, int32_t v, uint32_t b),
        (c, n, i, f, v, b), (void)0);
COMMAND(vkCmdDrawIndirect, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o, uint32_t n, uint32_t s), (c, b, o, n, s),
        LOOK(b));
COMMAND(vkCmdDrawIndexedIndirect, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o, uint32_t n, uint32_t s),
        (c, b, o, n, s), LOOK(b));
COMMAND(vkCmdDispatch, (VkCommandBuffer c, uint32_t x, uint32_t y, uint32_t z), (c, x, y, z), (void)0);
COMMAND(vkCmdDispatchIndirect, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o), (c, b, o), LOOK(b));
COMMAND(vkCmdPushConstants, (VkCommandBuffer c, VkPipelineLayout l, VkShaderStageFlags s, uint32_t o, uint32_t n,
        const void *v), (c, l, s, o, n, v), LOOK(l));
COMMAND(vkCmdBindDescriptorSets, (VkCommandBuffer c, VkPipelineBindPoint p, VkPipelineLayout l, uint32_t f, uint32_t n,
        const VkDescriptorSet *s, uint32_t m, const uint32_t *o), (c, p, l, f, n, s, m, o),
        LOOK(l); for (uint32_t i = 0; i < n; ++i) LOOK(s[i]));
COMMAND(vkCmdBindVertexBuffers, (VkCommandBuffer c, uint32_t f, uint32_t n, const VkBuffer *b, const VkDeviceSize *o),
        (c, f, n, b, o), for (uint32_t i = 0; i < n; ++i) LOOK(b[i]));
COMMAND(vkCmdCopyBuffer, (VkCommandBuffer c, VkBuffer a, VkBuffer b, uint32_t n, const VkBufferCopy *r), (c, a, b, n, r),
        LOOK(a); LOOK(b));
COMMAND(vkCmdCopyBufferToImage, (VkCommandBuffer c, VkBuffer a, VkImage b, VkImageLayout l, uint32_t n,
        const VkBufferImageCopy *r), (c, a, b, l, n, r), LOOK(a); LOOK(b));
COMMAND(vkCmdCopyImageToBuffer, (VkCommandBuffer c, VkImage a, VkImageLayout l, VkBuffer b, uint32_t n,
        const VkBufferImageCopy *r), (c, a, l, b, n, r), LOOK(a); LOOK(b));
COMMAND(vkCmdCopyImage, (VkCommandBuffer c, VkImage a, VkImageLayout k, VkImage b, VkImageLayout l, uint32_t n,
        const VkImageCopy *r), (c, a, k, b, l, n, r), LOOK(a); LOOK(b));
COMMAND(vkCmdResolveImage, (VkCommandBuffer c, VkImage a, VkImageLayout k, VkImage b, VkImageLayout l, uint32_t n,
        const VkImageResolve *r), (c, a, k, b, l, n, r), LOOK(a); LOOK(b));
COMMAND(vkCmdBlitImage, (VkCommandBuffer c, VkImage a, VkImageLayout k, VkImage b, VkImageLayout l, uint32_t n,
        const VkImageBlit *r, VkFilter f), (c, a, k, b, l, n, r, f), LOOK(a); LOOK(b));
COMMAND(vkCmdClearColorImage, (VkCommandBuffer c, VkImage a, VkImageLayout l, const VkClearColorValue *v, uint32_t n,
        const VkImageSubresourceRange *r), (c, a, l, v, n, r), LOOK(a));
COMMAND(vkCmdClearDepthStencilImage, (VkCommandBuffer c, VkImage a, VkImageLayout l, const VkClearDepthStencilValue *v,
        uint32_t n, const VkImageSubresourceRange *r), (c, a, l, v, n, r), LOOK(a));
COMMAND(vkCmdPipelineBarrier, (VkCommandBuffer c, VkPipelineStageFlags a, VkPipelineStageFlags b, VkDependencyFlags f,
        uint32_t l, const VkMemoryBarrier *m, uint32_t n, const VkBufferMemoryBarrier *x, uint32_t k,
        const VkImageMemoryBarrier *y), (c, a, b, f, l, m, n, x, k, y),
        for (uint32_t i = 0; i < n; ++i) LOOK(x[i].buffer); for (uint32_t i = 0; i < k; ++i) LOOK(y[i].image));
COMMAND(vkCmdResetQueryPool, (VkCommandBuffer c, VkQueryPool q, uint32_t f, uint32_t n), (c, q, f, n), LOOK(q));
COMMAND(vkCmdWriteTimestamp, (VkCommandBuffer c, VkPipelineStageFlagBits s, VkQueryPool q, uint32_t i), (c, s, q, i),
        LOOK(q));
COMMAND(vkCmdExecuteCommands, (VkCommandBuffer c, uint32_t n, const VkCommandBuffer *b), (c, n, b),
        for (uint32_t i = 0; i < n; ++i) LOOK(b[i]));
COMMAND(vkCmdBeginRenderPass, (VkCommandBuffer c, const VkRenderPassBeginInfo *p, VkSubpassContents s), (c, p, s),
        LOOK(p->renderPass); LOOK(p->framebuffer);
        for (const VkBaseInStructure *x = p->pNext; x; x = x->pNext)
            if (x->sType == VK_STRUCTURE_TYPE_RENDER_PASS_ATTACHMENT_BEGIN_INFO)
                for (uint32_t i = 0; i < ((const VkRenderPassAttachmentBeginInfo *)x)->attachmentCount; ++i)
                    LOOK(((const VkRenderPassAttachmentBeginInfo *)x)->pAttachments[i]));

static PFN_vkCmdBeginRenderingKHR begin_rendering;
static void my_vkCmdBeginRendering(VkCommandBuffer c, const VkRenderingInfo *r) {
    IN(c);
    for (uint32_t i = 0; i < r->colorAttachmentCount; ++i) {
        LOOK(r->pColorAttachments[i].imageView);
        LOOK(r->pColorAttachments[i].resolveImageView);
    }
    if (r->pDepthAttachment)
        LOOK(r->pDepthAttachment->imageView);
    if (r->pStencilAttachment)
        LOOK(r->pStencilAttachment->imageView);
    begin_rendering(c, r);
    OUT(c);
}
static PFN_vkCmdBindVertexBuffers2EXT bind_vertices;
static void my_vkCmdBindVertexBuffers2(VkCommandBuffer c, uint32_t f, uint32_t n, const VkBuffer *b,
                                       const VkDeviceSize *o, const VkDeviceSize *s, const VkDeviceSize *t) {
    IN(c);
    for (uint32_t i = 0; i < n; ++i)
        LOOK(b[i]);
    bind_vertices(c, f, n, b, o, s, t);
    OUT(c);
}
static PFN_vkVoidFunction my_vkGetDeviceProcAddr(VkDevice d, const char *name) {
    PFN_vkVoidFunction f = vkGetDeviceProcAddr(d, name);
    if (f && !strcmp(name, "vkCmdBeginRenderingKHR")) {
        begin_rendering = (PFN_vkCmdBeginRenderingKHR)f;
        return (PFN_vkVoidFunction)my_vkCmdBeginRendering;
    }
    if (f && !strcmp(name, "vkCmdBindVertexBuffers2EXT")) {
        bind_vertices = (PFN_vkCmdBindVertexBuffers2EXT)f;
        return (PFN_vkVoidFunction)my_vkCmdBindVertexBuffers2;
    }
    return f;
}
SWAP(vkGetDeviceProcAddr);
