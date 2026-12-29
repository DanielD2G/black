// Count calls separately from timing runs. See tools/tests/queue12.
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <vulkan/vulkan.h>

#define COUNT(name, result, args, call) \
    static atomic_uint name##_count; \
    static result count_##name args { \
        atomic_fetch_add_explicit(&name##_count, 1, memory_order_relaxed); \
        return name call; \
    } \
    __attribute__((used)) static const struct { const void *to, *from; } swap_##name \
        __attribute__((section("__DATA,__interpose"))) = {(const void *)count_##name, (const void *)name}

static atomic_uint transient, individual;
static VkResult create(VkDevice d, const VkCommandPoolCreateInfo *p, const VkAllocationCallbacks *a, VkCommandPool *out) {
    transient += !!(p->flags & VK_COMMAND_POOL_CREATE_TRANSIENT_BIT);
    individual += !!(p->flags & VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT);
    return vkCreateCommandPool(d, p, a, out);
}
__attribute__((used)) static const struct { const void *to, *from; } swap_create
    __attribute__((section("__DATA,__interpose"))) = {(const void *)create, (const void *)vkCreateCommandPool};

// A thread that begins buffers pays for its own resets.
static _Thread_local int records;
static atomic_uint resets, inline_resets, begins;
static VkResult reset(VkDevice d, VkCommandPool p, VkCommandPoolResetFlags f) {
    ++resets;
    inline_resets += records;
    return vkResetCommandPool(d, p, f);
}
static VkResult start(VkCommandBuffer c, const VkCommandBufferBeginInfo *b) {
    ++begins;
    records = 1;
    return vkBeginCommandBuffer(c, b);
}
__attribute__((used)) static const struct { const void *to, *from; } swap_reset
    __attribute__((section("__DATA,__interpose"))) = {(const void *)reset, (const void *)vkResetCommandPool};
__attribute__((used)) static const struct { const void *to, *from; } swap_start
    __attribute__((section("__DATA,__interpose"))) = {(const void *)start, (const void *)vkBeginCommandBuffer};
COUNT(vkQueueSubmit, VkResult, (VkQueue q, uint32_t n, const VkSubmitInfo *p, VkFence f), (q, n, p, f));
COUNT(vkCmdBindDescriptorSets, void, (VkCommandBuffer c, VkPipelineBindPoint p, VkPipelineLayout l, uint32_t i,
    uint32_t n, const VkDescriptorSet *s, uint32_t m, const uint32_t *o), (c, p, l, i, n, s, m, o));
COUNT(vkUpdateDescriptorSets, void, (VkDevice d, uint32_t n, const VkWriteDescriptorSet *w, uint32_t m,
    const VkCopyDescriptorSet *c), (d, n, w, m, c));
COUNT(vkCmdBeginRenderPass, void, (VkCommandBuffer c, const VkRenderPassBeginInfo *p, VkSubpassContents s), (c, p, s));
COUNT(vkCmdDispatch, void, (VkCommandBuffer c, uint32_t x, uint32_t y, uint32_t z), (c, x, y, z));
COUNT(vkCmdClearColorImage, void, (VkCommandBuffer c, VkImage image, VkImageLayout layout, const VkClearColorValue *value,
    uint32_t n, const VkImageSubresourceRange *ranges), (c, image, layout, value, n, ranges));
COUNT(vkCmdUpdateBuffer, void, (VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkDeviceSize n, const void *d),
      (c, b, o, n, d));
COUNT(vkCmdCopyBuffer, void, (VkCommandBuffer c, VkBuffer s, VkBuffer d, uint32_t n, const VkBufferCopy *r),
      (c, s, d, n, r));

// Count only dependencies between transfer writes. Reads and callbacks
// to the host at the end of the list can add unrelated barriers.
static atomic_uint copy_waits;
static void barrier(VkCommandBuffer c, VkPipelineStageFlags src, VkPipelineStageFlags dst, VkDependencyFlags flags,
                    uint32_t nm, const VkMemoryBarrier *m, uint32_t nb, const VkBufferMemoryBarrier *b,
                    uint32_t ni, const VkImageMemoryBarrier *img) {
    VkAccessFlags both = 0;
    for (unsigned i = 0; i < nm; ++i)
        both |= m[i].srcAccessMask & m[i].dstAccessMask;
    for (unsigned i = 0; i < nb; ++i)
        both |= b[i].srcAccessMask & b[i].dstAccessMask;
    if (both & VK_ACCESS_TRANSFER_WRITE_BIT)
        ++copy_waits;
    vkCmdPipelineBarrier(c, src, dst, flags, nm, m, nb, b, ni, img);
}
__attribute__((used)) static const struct { const void *to, *from; } swap_barrier
    __attribute__((section("__DATA,__interpose"))) = {(const void *)barrier, (const void *)vkCmdPipelineBarrier};

COUNT(vkCmdPushConstants, void, (VkCommandBuffer c, VkPipelineLayout l, VkShaderStageFlags stages,
                                uint32_t offset, uint32_t size, const void *data),
      (c, l, stages, offset, size, data));

static _Atomic(PFN_vkCmdBeginRenderingKHR) begin_rendering;
static atomic_uint dynamic;
static void rendering(VkCommandBuffer cmd, const VkRenderingInfo *info) {
    ++dynamic;
    atomic_load(&begin_rendering)(cmd, info);
}

static PFN_vkVoidFunction lookup(VkDevice d, const char *name) {
    PFN_vkVoidFunction fn = vkGetDeviceProcAddr(d, name);
    if (fn && !strcmp(name, "vkCmdBeginRenderingKHR")) {
        begin_rendering = (PFN_vkCmdBeginRenderingKHR)fn;
        return (PFN_vkVoidFunction)rendering;
    }
    return fn;
}
__attribute__((used)) static const struct { const void *to, *from; } swap_lookup
    __attribute__((section("__DATA,__interpose"))) = {(const void *)lookup, (const void *)vkGetDeviceProcAddr};

__attribute__((destructor)) static void report(void) {
    fprintf(stderr, "queue12 transient=%u individual=%u resets=%u inline=%u begins=%u submits=%u binds=%u updates=%u "
                    "passes=%u writes=%u copies=%u pushes=%u copy_waits=%u "
                    "dispatches=%u clears=%u\n",
            transient, individual, resets, inline_resets, begins, vkQueueSubmit_count,
            vkCmdBindDescriptorSets_count, vkUpdateDescriptorSets_count, vkCmdBeginRenderPass_count + dynamic,
            vkCmdUpdateBuffer_count, vkCmdCopyBuffer_count, vkCmdPushConstants_count,
            copy_waits, vkCmdDispatch_count, vkCmdClearColorImage_count);
}
