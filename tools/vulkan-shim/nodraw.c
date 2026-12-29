// Lets the Mac repeat a recorded frame whose shaders Metal cannot compile, to
// time the thread that records. Pipelines are stand-ins, and draws and what only
// they read do nothing; the rest reaches the driver. There is no picture. See tools/bench-frame12.
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <vulkan/vulkan.h>

#define SWAP(name, to) \
    __attribute__((used)) static const struct { const void *a, *b; } swap_##name \
        __attribute__((section("__DATA,__interpose"))) = {(const void *)to, (const void *)name}

enum { DRAWS, DISPATCHES, PASSES, SETS, UPDATES, RESETS, BEGINS, BARRIERS, KINDS };
static const char *const names[KINDS] = {"draws", "dispatches", "passes", "sets", "updates", "resets", "begins",
                                         "barriers"};
static atomic_ullong counts[KINDS];
static void count(int kind) {
    atomic_fetch_add_explicit(&counts[kind], 1, memory_order_relaxed);
}

static VkResult stand_in(uint32_t n, VkPipeline *out) {
    static atomic_ullong next = 0x1000;
    for (uint32_t i = 0; i < n; i++)
        out[i] = (VkPipeline)(uintptr_t)atomic_fetch_add(&next, 16);
    return VK_SUCCESS;
}
static VkResult graphics(VkDevice d, VkPipelineCache c, uint32_t n, const VkGraphicsPipelineCreateInfo *i,
                         const VkAllocationCallbacks *a, VkPipeline *out) {
    return stand_in(n, out);
}
static VkResult compute(VkDevice d, VkPipelineCache c, uint32_t n, const VkComputePipelineCreateInfo *i,
                        const VkAllocationCallbacks *a, VkPipeline *out) {
    return stand_in(n, out);
}
static void destroy(VkDevice d, VkPipeline p, const VkAllocationCallbacks *a) {}
static void bind(VkCommandBuffer c, VkPipelineBindPoint p, VkPipeline pipeline) {}
static void draw(VkCommandBuffer c, uint32_t n, uint32_t i, uint32_t f, uint32_t b) { count(DRAWS); }
static void indexed(VkCommandBuffer c, uint32_t n, uint32_t i, uint32_t f, int32_t v, uint32_t b) { count(DRAWS); }
static void indirect(VkCommandBuffer c, VkBuffer b, VkDeviceSize o, uint32_t n, uint32_t s) { count(DRAWS); }
static void counted(VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkBuffer m, VkDeviceSize p, uint32_t n,
                    uint32_t s) { count(DRAWS); }
static void dispatch(VkCommandBuffer c, uint32_t x, uint32_t y, uint32_t z) { count(DISPATCHES); }
static void dispatch_from(VkCommandBuffer c, VkBuffer b, VkDeviceSize o) { count(DISPATCHES); }
SWAP(vkCreateGraphicsPipelines, graphics);
SWAP(vkCreateComputePipelines, compute);
SWAP(vkDestroyPipeline, destroy);
SWAP(vkCmdBindPipeline, bind);
SWAP(vkCmdDraw, draw);
SWAP(vkCmdDrawIndexed, indexed);
SWAP(vkCmdDrawIndirect, indirect);
SWAP(vkCmdDrawIndexedIndirect, indirect);
SWAP(vkCmdDispatch, dispatch);
SWAP(vkCmdDispatchIndirect, dispatch_from);

static void pass(VkCommandBuffer c, const VkRenderPassBeginInfo *p, VkSubpassContents s) {
    count(PASSES);
    vkCmdBeginRenderPass(c, p, s);
}
static void sets(VkCommandBuffer c, VkPipelineBindPoint p, VkPipelineLayout l, uint32_t i, uint32_t n,
                 const VkDescriptorSet *s, uint32_t m, const uint32_t *o) {
    count(SETS);
}
static void update(VkDevice d, uint32_t n, const VkWriteDescriptorSet *w, uint32_t m, const VkCopyDescriptorSet *c) {
    count(UPDATES);
}
static VkResult reset(VkDevice d, VkCommandPool p, VkCommandPoolResetFlags f) {
    count(RESETS);
    return vkResetCommandPool(d, p, f);
}
static VkResult begin(VkCommandBuffer c, const VkCommandBufferBeginInfo *b) {
    count(BEGINS);
    return vkBeginCommandBuffer(c, b);
}
static void barrier(VkCommandBuffer c, VkPipelineStageFlags a, VkPipelineStageFlags b, VkDependencyFlags f, uint32_t l,
                    const VkMemoryBarrier *m, uint32_t n, const VkBufferMemoryBarrier *x, uint32_t k,
                    const VkImageMemoryBarrier *i) {
    count(BARRIERS);
    vkCmdPipelineBarrier(c, a, b, f, l, m, n, x, k, i);
}
SWAP(vkCmdBeginRenderPass, pass);
SWAP(vkCmdBindDescriptorSets, sets);
SWAP(vkUpdateDescriptorSets, update);
SWAP(vkResetCommandPool, reset);
SWAP(vkBeginCommandBuffer, begin);
SWAP(vkCmdPipelineBarrier, barrier);

static void vertices(VkCommandBuffer c, uint32_t f, uint32_t n, const VkBuffer *b, const VkDeviceSize *o) {}
static void indices(VkCommandBuffer c, VkBuffer b, VkDeviceSize o, VkIndexType t) {}
SWAP(vkCmdBindVertexBuffers, vertices);
SWAP(vkCmdBindIndexBuffer, indices);

// Nothing reads a descriptor, so the device can take null ones as an Adreno does.
static VkResult extensions(VkPhysicalDevice gpu, const char *layer, uint32_t *n, VkExtensionProperties *out) {
    uint32_t room = *n;
    VkResult rc = vkEnumerateDeviceExtensionProperties(gpu, layer, n, out);
    if (layer || rc < 0)
        return rc;
    if (out && *n < room)
        out[*n] = (VkExtensionProperties){VK_EXT_ROBUSTNESS_2_EXTENSION_NAME, 1};
    ++*n;
    return rc;
}
static void features(VkPhysicalDevice gpu, VkPhysicalDeviceFeatures2 *out) {
    vkGetPhysicalDeviceFeatures2(gpu, out);
    for (VkBaseOutStructure *s = out->pNext; s; s = s->pNext)
        if (s->sType == VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT)
            ((VkPhysicalDeviceRobustness2FeaturesEXT *)s)->nullDescriptor = VK_TRUE;
}
static VkResult device(VkPhysicalDevice gpu, const VkDeviceCreateInfo *in, const VkAllocationCallbacks *a,
                       VkDevice *out) {
    VkDeviceCreateInfo info = *in;
    const char **list = calloc(info.enabledExtensionCount + 1, sizeof *list);
    if (!list)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    info.enabledExtensionCount = 0;
    for (uint32_t i = 0; i < in->enabledExtensionCount; i++)
        if (strcmp(in->ppEnabledExtensionNames[i], VK_EXT_ROBUSTNESS_2_EXTENSION_NAME))
            list[info.enabledExtensionCount++] = in->ppEnabledExtensionNames[i];
    info.ppEnabledExtensionNames = list;
    for (VkBaseOutStructure *s = (VkBaseOutStructure *)&info; s->pNext;)
        if (s->pNext->sType == VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT)
            s->pNext = s->pNext->pNext;
        else
            s = s->pNext;
    VkResult rc = vkCreateDevice(gpu, &info, a, out);
    free(list);
    return rc;
}
SWAP(vkEnumerateDeviceExtensionProperties, extensions);
SWAP(vkGetPhysicalDeviceFeatures2, features);
SWAP(vkCreateDevice, device);

static _Atomic(PFN_vkCmdBeginRenderingKHR) begin_rendering;
static void rendering(VkCommandBuffer c, const VkRenderingInfo *info) {
    count(PASSES);
    atomic_load(&begin_rendering)(c, info);
}
static void vertices2(VkCommandBuffer c, uint32_t f, uint32_t n, const VkBuffer *b, const VkDeviceSize *o,
                      const VkDeviceSize *s, const VkDeviceSize *t) {}
static PFN_vkVoidFunction lookup(VkDevice d, const char *name) {
    PFN_vkVoidFunction fn = vkGetDeviceProcAddr(d, name);
    if (fn && !strcmp(name, "vkCmdBeginRenderingKHR")) {
        begin_rendering = (PFN_vkCmdBeginRenderingKHR)fn;
        return (PFN_vkVoidFunction)rendering;
    }
    if (fn && (!strcmp(name, "vkCmdDrawIndirectCountKHR") || !strcmp(name, "vkCmdDrawIndexedIndirectCountKHR")))
        return (PFN_vkVoidFunction)counted;
    if (fn && !strncmp(name, "vkCmdBindVertexBuffers2", 23))
        return (PFN_vkVoidFunction)vertices2;
    return fn;
}
SWAP(vkGetDeviceProcAddr, lookup);

// What the submitting thread spent, with the counts, twice a second. Instructions
// and cycles say more than time while other programs use the machine.
extern int thread_selfcounts(int type, uint64_t *out, size_t bytes);
static double seconds(clockid_t clock) {
    struct timespec t;
    clock_gettime(clock, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}
static void report(const char *who) {
    char line[512];
    int at = snprintf(line, sizeof line, "nodraw %s", who);
    for (int i = 0; i < KINDS; i++)
        at += snprintf(line + at, sizeof line - at, " %s=%llu", names[i], counts[i]);
    fprintf(stderr, "%s\n", line);
}
__attribute__((destructor)) static void total(void) {
    report("total");
}
static VkResult submit(VkQueue q, uint32_t n, const VkSubmitInfo *p, VkFence f) {
    static _Thread_local double last;
    static _Thread_local unsigned submits;
    VkResult rc = vkQueueSubmit(q, n, p, f);
    double now = seconds(CLOCK_MONOTONIC);
    ++submits;
    if (now - last >= .5) {
        char who[192];
        uint64_t spent[2] = {0};
        last = now;
        thread_selfcounts(1, spent, sizeof spent);
        snprintf(who, sizeof who, "thread=%p instructions=%llu cycles=%llu cpu=%.6f submits=%u", (void *)&last,
                 spent[0], spent[1], seconds(CLOCK_THREAD_CPUTIME_ID), submits);
        report(who);
    }
    return rc;
}
SWAP(vkQueueSubmit, submit);
