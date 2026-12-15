#pragma once

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <vulkan/vulkan.h>

enum {
    RGBA16_TARGET12 = 1u << 11,
    RGBA16_SAMPLE12 = 1u << 12,
    RGBA16_BLEND12 = 1u << 13,
    D32S8_TARGET12 = 1u << 14,
    R11G11B10_TARGET12 = 1u << 15,
    R11G11B10_SAMPLE12 = 1u << 16,
    R11G11B10_BLEND12 = 1u << 17,
    R11G11B10_STORAGE12 = 1u << 18,
    RGBA8_MSAA12 = 1u << 19,
    BGRA8_MSAA12 = 1u << 20,
    D32_MSAA12 = 1u << 21,
    R8_TARGET12 = 1u << 22,
    R8_SAMPLE12 = 1u << 23,
    R8_BLEND12 = 1u << 24,
    R8_STORAGE12 = 1u << 25,
    RGBA16_MSAA12 = 1u << 26,
    RGB10A2_TARGET12 = 1u << 27,
    RGB10A2_SAMPLE12 = 1u << 28,
    RGB10A2_BLEND12 = 1u << 29,
    RGB10A2_STORAGE12 = 1u << 30
};

#define R16_TARGET12 (UINT64_C(1) << 32)
#define R16_SAMPLE12 (UINT64_C(1) << 33)
#define R16_BLEND12 (UINT64_C(1) << 34)
#define R16_STORAGE12 (UINT64_C(1) << 35)
#define RG8_TARGET12 (UINT64_C(1) << 36)
#define RG8_SAMPLE12 (UINT64_C(1) << 37)
#define RG8_BLEND12 (UINT64_C(1) << 38)
#define RG8_STORAGE12 (UINT64_C(1) << 39)
#define RG16_TARGET12 (UINT64_C(1) << 40)
#define RG16_SAMPLE12 (UINT64_C(1) << 41)
#define RG16_BLEND12 (UINT64_C(1) << 42)
#define RG16_STORAGE12 (UINT64_C(1) << 43)
#define R16_UNORM_TARGET12 (UINT64_C(1) << 44)
#define R16_UNORM_SAMPLE12 (UINT64_C(1) << 45)
#define R16_UNORM_BLEND12 (UINT64_C(1) << 46)
#define R16_UNORM_STORAGE12 (UINT64_C(1) << 47)
#define R8_UINT_STORAGE12 (UINT64_C(1) << 48)
#define RGBA16_UNORM_TARGET12 (UINT64_C(1) << 53)
#define RGBA16_UNORM_SAMPLE12 (UINT64_C(1) << 54)
#define RGBA16_UNORM_BLEND12 (UINT64_C(1) << 55)
#define RGBA16_UNORM_STORAGE12 (UINT64_C(1) << 56)
#define INDEPENDENT_BLEND12 (UINT64_C(1) << 58)
#define DEPTH_CLAMP12 (UINT64_C(1) << 57)
#define ARRAY_STORAGE12(i) (UINT64_C(1) << (49 + (i)))

static const VkImageUsageFlags r8_uint_usage12 = VK_IMAGE_USAGE_STORAGE_BIT |
    VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
static const VkImageUsageFlags array_storage_usage12 = VK_IMAGE_USAGE_STORAGE_BIT |
    VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
enum { ARRAY_STORAGE_FORMATS12 = 4 };
static const VkFormat array_storage_formats12[ARRAY_STORAGE_FORMATS12] = {
    VK_FORMAT_R16G16B16A16_SFLOAT, VK_FORMAT_R32G32B32A32_SFLOAT,
    VK_FORMAT_R32G32B32A32_UINT, VK_FORMAT_R32G32B32A32_SINT};

enum { COLOR_R11G11B10, COLOR_R8, COLOR_RGB10A2, COLOR_R16, COLOR_RG8, COLOR_RG16, COLOR_R16_UNORM,
       COLOR_RGBA16_UNORM, COLOR_RG16_UNORM, COLOR_RGBA32, COLOR_R32, COLOR_RG32, EXTRA_COLORS12 };

typedef struct {
    VkFormat vk;
    uint64_t target, sample, blend, storage;
} ColorCaps12;

static const ColorCaps12 extra_colors12[EXTRA_COLORS12] = {
    [COLOR_R11G11B10] = {VK_FORMAT_B10G11R11_UFLOAT_PACK32, R11G11B10_TARGET12, R11G11B10_SAMPLE12,
                         R11G11B10_BLEND12, R11G11B10_STORAGE12},
    [COLOR_R8] = {VK_FORMAT_R8_UNORM, R8_TARGET12, R8_SAMPLE12, R8_BLEND12, R8_STORAGE12},
    [COLOR_RGB10A2] = {VK_FORMAT_A2B10G10R10_UNORM_PACK32, RGB10A2_TARGET12, RGB10A2_SAMPLE12,
                       RGB10A2_BLEND12, RGB10A2_STORAGE12},
    [COLOR_R16] = {VK_FORMAT_R16_SFLOAT, R16_TARGET12, R16_SAMPLE12, R16_BLEND12, R16_STORAGE12},
    [COLOR_RG8] = {VK_FORMAT_R8G8_UNORM, RG8_TARGET12, RG8_SAMPLE12, RG8_BLEND12, RG8_STORAGE12},
    [COLOR_RG16] = {VK_FORMAT_R16G16_SFLOAT, RG16_TARGET12, RG16_SAMPLE12, RG16_BLEND12, RG16_STORAGE12},
    [COLOR_R16_UNORM] = {VK_FORMAT_R16_UNORM, R16_UNORM_TARGET12, R16_UNORM_SAMPLE12,
                         R16_UNORM_BLEND12, R16_UNORM_STORAGE12},
    [COLOR_RGBA16_UNORM] = {VK_FORMAT_R16G16B16A16_UNORM, RGBA16_UNORM_TARGET12, RGBA16_UNORM_SAMPLE12,
                            RGBA16_UNORM_BLEND12, RGBA16_UNORM_STORAGE12},
    [COLOR_RG16_UNORM] = {VK_FORMAT_R16G16_UNORM, 1, 2, 4, 8},
    [COLOR_RGBA32] = {VK_FORMAT_R32G32B32A32_SFLOAT, 16, 32, 64, 128},
    [COLOR_R32] = {VK_FORMAT_R32_SFLOAT, 256, 512, 1024, 2048},
    [COLOR_RG32] = {VK_FORMAT_R32G32_SFLOAT, 4096, 8192, 16384, 32768}};

static unsigned extra_color12(VkFormat format) {
    for (unsigned i = 0; i < EXTRA_COLORS12; ++i)
        if (extra_colors12[i].vk == format)
            return i;
    return EXTRA_COLORS12;
}

enum { MSAA_RGBA, MSAA_BGRA, MSAA_RGBA16, MSAA_DEPTH, MSAA_FORMATS };

static const struct {
    uint32_t bit;
    VkFormat format;
    VkImageUsageFlags usage;
} msaa_formats12[MSAA_FORMATS] = {
    [MSAA_RGBA] = {RGBA8_MSAA12, VK_FORMAT_R8G8B8A8_UNORM, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                   VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT},
    [MSAA_BGRA] = {BGRA8_MSAA12, VK_FORMAT_B8G8R8A8_UNORM, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                   VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT},
    [MSAA_RGBA16] = {RGBA16_MSAA12, VK_FORMAT_R16G16B16A16_SFLOAT, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                     VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT},
    [MSAA_DEPTH] = {D32_MSAA12, VK_FORMAT_D32_SFLOAT,
                    VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT}};

typedef struct {
    char name[VK_MAX_PHYSICAL_DEVICE_NAME_SIZE];
    uint32_t vendor, device;
    uint64_t dedicated, shared;
    uint32_t driver;
} AdapterInfo;

typedef struct {
    VkPhysicalDevice physical;
    uint32_t family;
    AdapterInfo info;
    VkQueueFlags queue_flags;
    VkPipelineStageFlags shader_stages;
    VkPhysicalDeviceLimits limits;
    VkBool32 storage_rgba8, pixel_store11, color11[2], depth11, depth_linear11, depth12, depth_linear12;
    VkSampleCountFlags sampled_depth_counts11;
    VkExtent2D rgba16_extent11, sampled_depth_extent11, d32s8_extent12;
    VkImageFormatProperties msaa_limits12[MSAA_FORMATS], r8_uint_limits12;
    VkImageFormatProperties array_storage_limits12[ARRAY_STORAGE_FORMATS12];
    VkBool32 blit_bgra12;
    uint32_t timestamp_bits;
    uint64_t d3d12, extended_colors12;
    float timestamp_ns, max_lod_bias, max_anisotropy;
    VkBool32 bc, cube_array, tessellation;
} Adapter;

static uint64_t color_features12(const Adapter *adapter, unsigned family) {
    return family >= COLOR_RG16_UNORM ? adapter->extended_colors12 : adapter->d3d12;
}

typedef struct {
    VkInstance instance;
    uint32_t refs, count, api11;
    Adapter *items;
} Catalog;

static int graphics_queue(VkPhysicalDevice physical, Adapter *adapter) {
    uint32_t count = 0;
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &count, NULL);
    if (!count)
        return 0;
    VkQueueFamilyProperties *queues = calloc(count, sizeof(*queues));
    if (!queues)
        return -1;
    vkGetPhysicalDeviceQueueFamilyProperties(physical, &count, queues);
    uint32_t i = count;
    for (uint32_t j = 0; j < count; ++j) {
        if (!queues[j].queueCount || !(queues[j].queueFlags & VK_QUEUE_GRAPHICS_BIT))
            continue;
        if (i == count)
            i = j;
        if (queues[j].queueFlags & VK_QUEUE_COMPUTE_BIT) {
            i = j;
            break;
        }
    }
    if (i < count) {
        adapter->queue_flags = queues[i].queueFlags;
        adapter->timestamp_bits = queues[i].timestampValidBits;
        adapter->family = i;
    }
    free(queues);
    return i < count;
}

static void check_msaa12(Adapter *adapter, unsigned i) {
    VkSampleCountFlags counts = i == MSAA_DEPTH ? adapter->limits.framebufferDepthSampleCounts
                                                : adapter->limits.framebufferColorSampleCounts;
    VkImageFormatProperties *limits = &adapter->msaa_limits12[i];
    if ((counts & VK_SAMPLE_COUNT_4_BIT) &&
        vkGetPhysicalDeviceImageFormatProperties(adapter->physical, msaa_formats12[i].format,
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, msaa_formats12[i].usage, 0, limits) == VK_SUCCESS &&
        (limits->sampleCounts & VK_SAMPLE_COUNT_4_BIT))
        adapter->d3d12 |= msaa_formats12[i].bit;
}

static void adapter_info(Adapter *adapter, const VkPhysicalDeviceProperties *props) {
    VkPhysicalDevice physical = adapter->physical;
    AdapterInfo *info = &adapter->info;
    snprintf(info->name, sizeof(info->name), "%s", props->deviceName);
    info->vendor = props->vendorID;
    info->device = props->deviceID;
    info->driver = props->driverVersion;
    adapter->timestamp_ns = props->limits.timestampPeriod;
    VkPhysicalDeviceMemoryProperties memory;
    vkGetPhysicalDeviceMemoryProperties(physical, &memory);
    // UMA device-local heaps are shared RAM, not dedicated video memory.
    for (uint32_t i = 0; i < memory.memoryHeapCount; ++i) {
        VkMemoryHeap heap = memory.memoryHeaps[i];
        if (props->deviceType == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU &&
            (heap.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT))
            info->dedicated += heap.size;
        else
            info->shared += heap.size;
    }
    VkPhysicalDeviceFeatures features;
    vkGetPhysicalDeviceFeatures(physical, &features);
    adapter->max_lod_bias = props->limits.maxSamplerLodBias;
    adapter->max_anisotropy = features.samplerAnisotropy ? props->limits.maxSamplerAnisotropy : 0;
    adapter->bc = features.textureCompressionBC;
    adapter->pixel_store11 = features.fragmentStoresAndAtomics;
    adapter->cube_array = features.imageCubeArray;
    adapter->tessellation = features.tessellationShader;
    if (features.depthClamp)
        adapter->d3d12 |= DEPTH_CLAMP12;
    if (features.independentBlend)
        adapter->d3d12 |= INDEPENDENT_BLEND12;
    uint32_t mrt = props->limits.maxColorAttachments;
    if (mrt > props->limits.maxFragmentOutputAttachments)
        mrt = props->limits.maxFragmentOutputAttachments;
    adapter->d3d12 |= (uint64_t)(mrt > 8 ? 8 : mrt) << 59;
    VkFormatProperties format;
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_R8G8B8A8_UNORM, &format);
    uint32_t v = props->apiVersion;
    const VkPhysicalDeviceLimits *limits = &props->limits;
    VkFormatFeatureFlags rgba = VK_FORMAT_FEATURE_TRANSFER_SRC_BIT |
                                VK_FORMAT_FEATURE_TRANSFER_DST_BIT |
                                VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT;
    VkFormatFeatureFlags flags = format.optimalTilingFeatures;
    adapter->limits = props->limits;
    adapter->storage_rgba8 = (flags & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT) != 0;
    const VkFormatFeatureFlags color = rgba | VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT;
    adapter->color11[0] = (flags & color) == color;
    if (adapter->color11[0])
        check_msaa12(adapter, MSAA_RGBA);
    adapter->shader_stages = VK_PIPELINE_STAGE_VERTEX_SHADER_BIT | VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT;
    if (adapter->queue_flags & VK_QUEUE_COMPUTE_BIT)
        adapter->shader_stages |= VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
    if ((flags & rgba) == rgba)
        adapter->d3d12 |= 1;
    const VkFormatFeatureFlags sample = VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT |
                                        VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT |
                                        VK_FORMAT_FEATURE_TRANSFER_SRC_BIT | VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    if ((flags & sample) == sample) {
        adapter->d3d12 |= 8;
        if (adapter->storage_rgba8 && (adapter->queue_flags & VK_QUEUE_COMPUTE_BIT))
            adapter->d3d12 |= 16;
    }
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_B8G8R8A8_UNORM, &format);
    adapter->blit_bgra12 = (flags & VK_FORMAT_FEATURE_BLIT_DST_BIT) &&
                           (format.optimalTilingFeatures & VK_FORMAT_FEATURE_BLIT_SRC_BIT);
    if ((format.optimalTilingFeatures & color) == color)
        check_msaa12(adapter, MSAA_BGRA);
    if ((format.optimalTilingFeatures & rgba) == rgba)
        adapter->d3d12 |= 32;
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= 64;
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_R8G8B8A8_SRGB, &format);
    adapter->color11[1] = (format.optimalTilingFeatures & color) == color;
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= 128;
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_B8G8R8A8_SRGB, &format);
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= 256;
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_D32_SFLOAT_S8_UINT, &format);
    const VkFormatFeatureFlags depth = VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT |
                                       VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    adapter->depth11 = (format.optimalTilingFeatures & depth) == depth;
    VkImageFormatProperties d32s8;
    if (adapter->depth11 &&
        vkGetPhysicalDeviceImageFormatProperties(physical, VK_FORMAT_D32_SFLOAT_S8_UINT,
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL,
            VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT,
            0, &d32s8) == VK_SUCCESS && (d32s8.sampleCounts & VK_SAMPLE_COUNT_1_BIT)) {
        adapter->d3d12 |= D32S8_TARGET12;
        adapter->d32s8_extent12 = (VkExtent2D){d32s8.maxExtent.width, d32s8.maxExtent.height};
    }
    if (adapter->depth11 && (format.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT) &&
        vkGetPhysicalDeviceImageFormatProperties(physical, VK_FORMAT_D32_SFLOAT_S8_UINT,
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
            VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT, 0, &d32s8) == VK_SUCCESS &&
        (d32s8.sampleCounts & VK_SAMPLE_COUNT_1_BIT)) {
        adapter->sampled_depth_counts11 = d32s8.sampleCounts & adapter->limits.framebufferDepthSampleCounts &
                                          adapter->limits.framebufferStencilSampleCounts &
                                          adapter->limits.sampledImageDepthSampleCounts;
        adapter->sampled_depth_extent11 = (VkExtent2D){d32s8.maxExtent.width, d32s8.maxExtent.height};
        adapter->depth_linear11 =
            (format.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT) != 0;
    }
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_D32_SFLOAT, &format);
    adapter->depth12 = (format.optimalTilingFeatures & depth) == depth;
    if (adapter->depth12)
        check_msaa12(adapter, MSAA_DEPTH);
    if (adapter->depth12 && (format.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT)) {
        adapter->d3d12 |= 1024;
        adapter->depth_linear12 =
            (format.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT) != 0;
    }
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_R16G16B16A16_SFLOAT, &format);
    VkImageFormatProperties hdr;
    if ((format.optimalTilingFeatures & (color | sample)) == (color | sample) &&
        vkGetPhysicalDeviceImageFormatProperties(physical, VK_FORMAT_R16G16B16A16_SFLOAT,
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL,
            VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
            VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT,
            0, &hdr) == VK_SUCCESS && (hdr.sampleCounts & VK_SAMPLE_COUNT_1_BIT)) {
        adapter->rgba16_extent11 = (VkExtent2D){hdr.maxExtent.width, hdr.maxExtent.height};
    }
    if ((format.optimalTilingFeatures & rgba) == rgba)
        adapter->d3d12 |= RGBA16_TARGET12;
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= RGBA16_SAMPLE12;
    if ((format.optimalTilingFeatures & color) == color) {
        adapter->d3d12 |= RGBA16_BLEND12;
        check_msaa12(adapter, MSAA_RGBA16);
    }
    for (unsigned i = 0; i < EXTRA_COLORS12; ++i) {
        const ColorCaps12 *caps = &extra_colors12[i];
        vkGetPhysicalDeviceFormatProperties(physical, caps->vk, &format);
        if ((format.optimalTilingFeatures & sample) != sample)
            continue;
        uint64_t *features = i >= COLOR_RG16_UNORM ? &adapter->extended_colors12 : &adapter->d3d12;
        *features |= caps->sample;
        if ((format.optimalTilingFeatures & rgba) == rgba)
            *features |= caps->target;
        if ((format.optimalTilingFeatures & color) == color)
            *features |= caps->blend;
        if (format.optimalTilingFeatures & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT)
            *features |= caps->storage;
    }
    const VkFormatFeatureFlags storage = VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT |
        VK_FORMAT_FEATURE_TRANSFER_SRC_BIT | VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    for (unsigned i = 0; i < ARRAY_STORAGE_FORMATS12; ++i) {
        VkFormat vk = array_storage_formats12[i];
        VkImageFormatProperties *props = &adapter->array_storage_limits12[i];
        VkFormatFeatureFlags required = storage | VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
        if (vk == VK_FORMAT_R16G16B16A16_SFLOAT)
            required |= VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT;
        vkGetPhysicalDeviceFormatProperties(physical, vk, &format);
        if ((format.optimalTilingFeatures & required) == required &&
            vkGetPhysicalDeviceImageFormatProperties(physical, vk, VK_IMAGE_TYPE_2D,
                VK_IMAGE_TILING_OPTIMAL, array_storage_usage12, 0, props) == VK_SUCCESS &&
            (props->sampleCounts & VK_SAMPLE_COUNT_1_BIT) && props->maxArrayLayers > 1)
            adapter->d3d12 |= ARRAY_STORAGE12(i);
    }
    vkGetPhysicalDeviceFormatProperties(physical, VK_FORMAT_R8_UINT, &format);
    if ((format.optimalTilingFeatures & storage) == storage &&
        vkGetPhysicalDeviceImageFormatProperties(physical, VK_FORMAT_R8_UINT, VK_IMAGE_TYPE_2D,
            VK_IMAGE_TILING_OPTIMAL, r8_uint_usage12, 0, &adapter->r8_uint_limits12) == VK_SUCCESS &&
        (adapter->r8_uint_limits12.sampleCounts & VK_SAMPLE_COUNT_1_BIT))
        adapter->d3d12 |= R8_UINT_STORAGE12;
    if (props->deviceType == VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU) {
        VkMemoryPropertyFlags shared = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT |
                                       VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT;
        for (uint32_t i = 0; i < memory.memoryTypeCount; ++i)
            if ((memory.memoryTypes[i].propertyFlags & shared) == shared)
                adapter->d3d12 |= 2;
    }
    // Physical prerequisites for the opt-in creation path only, not a D3D feature level.
    if (v >= VK_API_VERSION_1_1 && (adapter->d3d12 & 1) &&
        (flags & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT) &&
        (adapter->queue_flags & VK_QUEUE_COMPUTE_BIT) &&
        limits->maxImageDimension2D >= 16384 && limits->maxImageArrayLayers >= 2048 &&
        limits->maxColorAttachments >= 8 && limits->maxComputeWorkGroupInvocations >= 1024 &&
        limits->maxPerStageDescriptorSamplers >= 16 &&
        limits->maxPerStageDescriptorSampledImages >= 128 &&
        limits->maxPerStageDescriptorStorageBuffers >= 8 &&
        limits->maxPerStageDescriptorStorageImages >= 8 &&
        features.independentBlend && features.fragmentStoresAndAtomics &&
        features.geometryShader && features.tessellationShader)
        adapter->d3d12 |= 4;
    fprintf(stderr,
            "Vulkan adapter: %s vendor=%04x device=%04x api=%u.%u.%u driver=0x%x "
            "dedicated_bytes=%" PRIu64 " shared_bytes=%" PRIu64 " max_texture_2d=%u "
            "rgba8_optimal=0x%x bc=%u astc_ldr=%u anisotropy=%u\n",
            info->name, info->vendor, info->device, VK_VERSION_MAJOR(v), VK_VERSION_MINOR(v),
            VK_VERSION_PATCH(v), props->driverVersion, info->dedicated, info->shared,
            props->limits.maxImageDimension2D, flags,
            features.textureCompressionBC, features.textureCompressionASTC_LDR,
            features.samplerAnisotropy);
    fprintf(stderr,
            "Vulkan limits: attachments=%u image_layers=%u workgroup=%u "
            "samplers=%u sampled_images=%u storage_buffers=%u storage_images=%u "
            "geometry=%u tessellation=%u sparse=%u sparse2d=%u fragment_atomics=%u "
            "independent_blend=%u logic_op=%u shader_int64=%u shader_float64=%u\n",
            props->limits.maxColorAttachments, props->limits.maxImageArrayLayers,
            props->limits.maxComputeWorkGroupInvocations, props->limits.maxPerStageDescriptorSamplers,
            props->limits.maxPerStageDescriptorSampledImages,
            props->limits.maxPerStageDescriptorStorageBuffers,
            props->limits.maxPerStageDescriptorStorageImages,
            features.geometryShader, features.tessellationShader, features.sparseBinding,
            features.sparseResidencyImage2D, features.fragmentStoresAndAtomics,
            features.independentBlend, features.logicOp, features.shaderInt64, features.shaderFloat64);
}

static int enumerate(Catalog *catalog) {
    VkInstanceCreateInfo instance = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    VkApplicationInfo app = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
                             .apiVersion = VK_API_VERSION_1_1};
    PFN_vkEnumerateInstanceVersion version = (PFN_vkEnumerateInstanceVersion)
        vkGetInstanceProcAddr(NULL, "vkEnumerateInstanceVersion");
    uint32_t api;
    if (version && version(&api) == VK_SUCCESS && api >= VK_API_VERSION_1_1) {
        catalog->api11 = 1;
        instance.pApplicationInfo = &app;
    }
    VkResult rc = vkCreateInstance(&instance, NULL, &catalog->instance);
    if (rc != VK_SUCCESS)
        return rc;
    uint32_t count = 0;
    rc = vkEnumeratePhysicalDevices(catalog->instance, &count, NULL);
    if (rc != VK_SUCCESS || !count)
        return rc;
    catalog->items = calloc(count, sizeof(Adapter));
    if (!catalog->items)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkPhysicalDevice *devices = calloc(count, sizeof(*devices));
    if (!devices)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    rc = vkEnumeratePhysicalDevices(catalog->instance, &count, devices);
    for (uint32_t i = 0; rc == VK_SUCCESS && i < count; ++i) {
        VkPhysicalDeviceProperties props;
        vkGetPhysicalDeviceProperties(devices[i], &props);
        if (props.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU)
            continue;
        Adapter *item = &catalog->items[catalog->count];
        int found = graphics_queue(devices[i], item);
        if (found < 0) {
            rc = VK_ERROR_OUT_OF_HOST_MEMORY;
            break;
        }
        if (!found)
            continue;
        item->physical = devices[i];
        adapter_info(item, &props);
        ++catalog->count;
    }
    free(devices);
    return rc;
}

void black_catalog_release(Catalog *catalog) {
    if (!catalog || --catalog->refs)
        return;
    if (catalog->instance)
        vkDestroyInstance(catalog->instance, NULL);
    free(catalog->items);
    free(catalog);
}

int black_catalog_open(Catalog **out, uint32_t *count) {
    Catalog *catalog = calloc(1, sizeof(Catalog));
    if (!catalog)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    catalog->refs = 1;
    int result = enumerate(catalog);
    if (result != VK_SUCCESS) {
        black_catalog_release(catalog);
        return result;
    }
    *out = catalog;
    *count = catalog->count;
    return VK_SUCCESS;
}

const AdapterInfo *black_catalog_info(const Catalog *catalog, uint32_t index) {
    return index < catalog->count ? &catalog->items[index].info : NULL;
}

uint64_t black_catalog_d3d12(const Catalog *catalog, uint32_t index) {
    return index < catalog->count ? catalog->items[index].d3d12 : 0;
}
