// Makes the Vulkan of the Mac pass for that of an Adreno with geometry shaders, so
// that what Black only does there can be tested: native/untiled12.h and the choice
// between tiles and none. The only geometry shader of these probes is the one of the
// empty draw that asks for no tiles. MoltenVK has none, so it is left out of the
// pipeline. tools/probe-suite.py uses it in the modes of ADRENO there. For any probe:
//   tools/mac-build --adreno
//   BLACK_TEST_SWITCHES="DYLD_INSERT_LIBRARIES=target/adreno.dylib BLACK_UNTILED11=2" tools/mac-probes NAME
//
//   ADRENO_TIMES=N     The times that native/trial11.h and native/tuner12.h ask for are
//                      random. Every way to draw a pass wins sometimes, and the image may
//                      never depend on it.
//   ADRENO_TIMES=ways  They tell how the pass was drawn: 1 to 2 us in its faster way, and
//                      3 to 4 us in the other one. With an odd number of draws it is faster
//                      without tiles, and with an even one in tiles.
//   ADRENO_TIMES=0     The queries cannot be created.
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

#define SWAP(name) __attribute__((used)) static const struct { const void *to, *from; } swap_##name \
    __attribute__((section("__DATA,__interpose"))) = {(const void *)adreno_##name, (const void *)name}

enum { QUALCOMM = 0x5143, CLOCKS = 128 };
static atomic_uint empty;
static _Atomic(VkQueryPool) clocks;
// The commands between the two timestamps of a clock, and what each one saw there.
static _Atomic(VkCommandBuffer) timed;
static atomic_uint draws, untiled, slow[CLOCKS / 2];

static void adreno_vkGetPhysicalDeviceProperties(VkPhysicalDevice gpu, VkPhysicalDeviceProperties *out) {
    vkGetPhysicalDeviceProperties(gpu, out);
    out->vendorID = QUALCOMM;
}
SWAP(vkGetPhysicalDeviceProperties);

static void adreno_vkGetPhysicalDeviceProperties2(VkPhysicalDevice gpu, VkPhysicalDeviceProperties2 *out) {
    vkGetPhysicalDeviceProperties2(gpu, out);
    out->properties.vendorID = QUALCOMM;
    if (getenv("ADRENO_SMALL_POOL"))
        for (VkBaseOutStructure *s = out->pNext; s; s = s->pNext)
            if (s->sType == VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_INDEXING_PROPERTIES)
                ((VkPhysicalDeviceDescriptorIndexingProperties *)s)->maxUpdateAfterBindDescriptorsInAllPools = 1002048;
}
SWAP(vkGetPhysicalDeviceProperties2);

static void adreno_vkGetPhysicalDeviceFeatures(VkPhysicalDevice gpu, VkPhysicalDeviceFeatures *out) {
    vkGetPhysicalDeviceFeatures(gpu, out);
    out->geometryShader = VK_TRUE;
}
SWAP(vkGetPhysicalDeviceFeatures);

static void adreno_vkGetPhysicalDeviceFeatures2(VkPhysicalDevice gpu, VkPhysicalDeviceFeatures2 *out) {
    vkGetPhysicalDeviceFeatures2(gpu, out);
    out->features.geometryShader = VK_TRUE;
}
SWAP(vkGetPhysicalDeviceFeatures2);

static VkResult adreno_vkCreateDevice(VkPhysicalDevice gpu, const VkDeviceCreateInfo *info,
                                      const VkAllocationCallbacks *memory, VkDevice *out) {
    VkDeviceCreateInfo copy = *info;
    VkPhysicalDeviceFeatures features;
    if (info->pEnabledFeatures) {
        features = *info->pEnabledFeatures;
        features.geometryShader = VK_FALSE;
        copy.pEnabledFeatures = &features;
    }
    for (VkBaseOutStructure *s = (void *)info->pNext; s; s = s->pNext)
        if (s->sType == VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2)
            ((VkPhysicalDeviceFeatures2 *)s)->features.geometryShader = VK_FALSE;
    return vkCreateDevice(gpu, &copy, memory, out);
}
SWAP(vkCreateDevice);

static VkResult adreno_vkCreateGraphicsPipelines(VkDevice device, VkPipelineCache cache, uint32_t count,
                                                 const VkGraphicsPipelineCreateInfo *infos,
                                                 const VkAllocationCallbacks *memory, VkPipeline *out) {
    if (count != 1 || infos->stageCount != 2 || infos->pStages[1].stage != VK_SHADER_STAGE_GEOMETRY_BIT)
        return vkCreateGraphicsPipelines(device, cache, count, infos, memory, out);
    if (!cache)
        fprintf(stderr, "adreno: a pipeline without tiles is not kept\n");
    VkGraphicsPipelineCreateInfo copy = *infos;
    copy.stageCount = 1;
    return vkCreateGraphicsPipelines(device, cache, count, &copy, memory, out);
}
SWAP(vkCreateGraphicsPipelines);

static void adreno_vkCmdDraw(VkCommandBuffer cmd, uint32_t vertices, uint32_t instances, uint32_t first, uint32_t base) {
    empty += !instances;
    if (cmd == timed)
        ++*(instances ? &draws : &untiled);
    vkCmdDraw(cmd, vertices, instances, first, base);
}
SWAP(vkCmdDraw);

static void adreno_vkCmdDrawIndirect(VkCommandBuffer cmd, VkBuffer args, VkDeviceSize offset, uint32_t count, uint32_t stride) {
    draws += cmd == timed;
    vkCmdDrawIndirect(cmd, args, offset, count, stride);
}
SWAP(vkCmdDrawIndirect);

static void adreno_vkCmdWriteTimestamp(VkCommandBuffer cmd, VkPipelineStageFlagBits stage, VkQueryPool pool, uint32_t query) {
    if (pool == clocks && query % 2)
        slow[query / 2] = draws % 2 != untiled, timed = VK_NULL_HANDLE;
    else if (pool == clocks)
        timed = cmd, draws = untiled = 0;
    vkCmdWriteTimestamp(cmd, stage, pool, query);
}
SWAP(vkCmdWriteTimestamp);

static const char *times(void) { return getenv("ADRENO_TIMES"); }
static int tell_ways(void) { return times() && !strcmp(times(), "ways"); }

static VkResult adreno_vkCreateQueryPool(VkDevice device, const VkQueryPoolCreateInfo *info,
                                         const VkAllocationCallbacks *memory, VkQueryPool *out) {
    const int ours = info->queryCount == CLOCKS && times();
    if (ours && !tell_ways() && !atoi(times()))
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    const VkResult rc = vkCreateQueryPool(device, info, memory, out);
    if (ours && !rc) {
        srandom((unsigned)atoi(times()));
        clocks = *out;
    }
    return rc;
}
SWAP(vkCreateQueryPool);

static VkResult adreno_vkGetQueryPoolResults(VkDevice device, VkQueryPool pool, uint32_t first, uint32_t count,
                                             size_t size, void *out, VkDeviceSize step, VkQueryResultFlags flags) {
    const VkResult rc = vkGetQueryPoolResults(device, pool, first, count, size, out, step, flags);
    if (!rc && pool == clocks)
        ((uint64_t *)out)[1] = ((uint64_t *)out)[0] + 1000 + (uint64_t)random() % 1000 +
                               (tell_ways() ? 2000 * slow[first / 2] : 0);
    return rc;
}
SWAP(vkGetQueryPoolResults);

__attribute__((destructor)) static void say(void) { fprintf(stderr, "adreno: %u passes without tiles\n", empty); }
