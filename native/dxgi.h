#pragma once

#include <inttypes.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <vulkan/vulkan.h>
#include "adreno_profile.h"

enum { UMA12 = 2 }; // shared with d3d12/features.rs

// DXGI resource format, typed default, family, and physical block layout.
// A family root with a different primary is typeless. Depth overrides for
// R16/R32 are selected from the resource flags at image creation.
typedef struct {
    VkFormat vk;
    uint8_t primary, family, bytes, dim, alternate;
    uint16_t sample_bit;
} SurfaceFormat12;

#define F12(id, family, vk, bytes) [id] = {VK_FORMAT_##vk, id, family, bytes, 1, 0, 0}
#define BASE12(id, typed, vk, bytes, alt, bit) [id] = {VK_FORMAT_##vk, typed, id, bytes, 1, alt, bit}
#define BC12(id, vk, alt, bytes, bit) \
    [id] = {VK_FORMAT_##vk, id + 1, id, bytes, 4, id + 2, 1 << bit}, \
    [id + 1] = {VK_FORMAT_##vk, id + 1, id, bytes, 4, 0, 0}, \
    [id + 2] = {VK_FORMAT_##alt, id + 2, id, bytes, 4, 0, 0}
static const SurfaceFormat12 surface_formats12[] = {
    BASE12(1, 2, R32G32B32A32_SFLOAT, 16, 0, 0),
    F12(2, 1, R32G32B32A32_SFLOAT, 16), F12(3, 1, R32G32B32A32_UINT, 16), F12(4, 1, R32G32B32A32_SINT, 16),
    BASE12(5, 6, R32G32B32_SFLOAT, 12, 0, 0),
    F12(6, 5, R32G32B32_SFLOAT, 12), F12(7, 5, R32G32B32_UINT, 12), F12(8, 5, R32G32B32_SINT, 12),
    BASE12(9, 10, R16G16B16A16_SFLOAT, 8, 0, 0),
    F12(10, 9, R16G16B16A16_SFLOAT, 8), F12(11, 9, R16G16B16A16_UNORM, 8),
    F12(12, 9, R16G16B16A16_UINT, 8), F12(13, 9, R16G16B16A16_SNORM, 8), F12(14, 9, R16G16B16A16_SINT, 8),
    BASE12(15, 16, R32G32_SFLOAT, 8, 0, 0),
    F12(16, 15, R32G32_SFLOAT, 8), F12(17, 15, R32G32_UINT, 8), F12(18, 15, R32G32_SINT, 8),
    BASE12(19, 20, D32_SFLOAT_S8_UINT, 8, 0, 0),
    F12(20, 19, D32_SFLOAT_S8_UINT, 8), F12(21, 19, D32_SFLOAT_S8_UINT, 8), F12(22, 19, D32_SFLOAT_S8_UINT, 8),
    BASE12(23, 24, A2B10G10R10_UNORM_PACK32, 4, 0, 0),
    F12(24, 23, A2B10G10R10_UNORM_PACK32, 4), F12(25, 23, A2B10G10R10_UINT_PACK32, 4),
    F12(26, 26, B10G11R11_UFLOAT_PACK32, 4),
    BASE12(27, 28, R8G8B8A8_UNORM, 4, 29, 0),
    F12(28, 27, R8G8B8A8_UNORM, 4), F12(29, 27, R8G8B8A8_SRGB, 4), F12(30, 27, R8G8B8A8_UINT, 4),
    F12(31, 27, R8G8B8A8_SNORM, 4), F12(32, 27, R8G8B8A8_SINT, 4),
    BASE12(33, 34, R16G16_SFLOAT, 4, 35, 1 << 9),
    F12(34, 33, R16G16_SFLOAT, 4), F12(35, 33, R16G16_UNORM, 4), F12(36, 33, R16G16_UINT, 4),
    F12(37, 33, R16G16_SNORM, 4), F12(38, 33, R16G16_SINT, 4),
    BASE12(39, 41, R32_SFLOAT, 4, 0, 0),
    F12(40, 39, D32_SFLOAT, 4), F12(41, 39, R32_SFLOAT, 4), F12(42, 39, R32_UINT, 4), F12(43, 39, R32_SINT, 4),
    BASE12(44, 45, D24_UNORM_S8_UINT, 4, 0, 0),
    F12(45, 44, D24_UNORM_S8_UINT, 4), F12(46, 44, D24_UNORM_S8_UINT, 4), F12(47, 44, D24_UNORM_S8_UINT, 4),
    BASE12(48, 49, R8G8_UNORM, 2, 0, 2),
    F12(49, 48, R8G8_UNORM, 2), F12(50, 48, R8G8_UINT, 2), F12(51, 48, R8G8_SNORM, 2), F12(52, 48, R8G8_SINT, 2),
    BASE12(53, 54, R16_SFLOAT, 2, 0, 1 << 10),
    F12(54, 53, R16_SFLOAT, 2), F12(55, 53, D16_UNORM, 2), F12(56, 53, R16_UNORM, 2),
    F12(57, 53, R16_UINT, 2), F12(58, 53, R16_SNORM, 2), F12(59, 53, R16_SINT, 2),
    BASE12(60, 61, R8_UNORM, 1, 0, 1),
    F12(61, 60, R8_UNORM, 1), F12(62, 60, R8_UINT, 1), F12(63, 60, R8_SNORM, 1), F12(64, 60, R8_SINT, 1),
    F12(65, 65, R8_UNORM, 1), F12(67, 67, E5B9G9R9_UFLOAT_PACK32, 4),
    F12(68, 68, B8G8R8G8_422_UNORM, 0), F12(69, 69, G8B8G8R8_422_UNORM, 0),
    BC12(70, BC1_RGBA_UNORM_BLOCK, BC1_RGBA_SRGB_BLOCK, 8, 2),
    BC12(73, BC2_UNORM_BLOCK, BC2_SRGB_BLOCK, 16, 3),
    BC12(76, BC3_UNORM_BLOCK, BC3_SRGB_BLOCK, 16, 4),
    BC12(79, BC4_UNORM_BLOCK, BC4_SNORM_BLOCK, 8, 5),
    BC12(82, BC5_UNORM_BLOCK, BC5_SNORM_BLOCK, 16, 6),
    F12(85, 85, R5G6B5_UNORM_PACK16, 2), F12(86, 86, A1R5G5B5_UNORM_PACK16, 2),
    F12(87, 90, B8G8R8A8_UNORM, 4), F12(88, 92, B8G8R8A8_UNORM, 4),
    BASE12(90, 87, B8G8R8A8_UNORM, 4, 91, 0), F12(91, 90, B8G8R8A8_SRGB, 4),
    BASE12(92, 88, B8G8R8A8_UNORM, 4, 93, 0), F12(93, 92, B8G8R8A8_SRGB, 4),
    BC12(94, BC6H_UFLOAT_BLOCK, BC6H_SFLOAT_BLOCK, 16, 7),
    BC12(97, BC7_UNORM_BLOCK, BC7_SRGB_BLOCK, 16, 8),
    F12(100, 100, R8G8B8A8_UNORM, 4), F12(101, 101, A2B10G10R10_UNORM_PACK32, 4),
    F12(102, 102, R16G16B16A16_UNORM, 8),
    F12(103, 103, G8_B8R8_2PLANE_420_UNORM, 0),
    F12(104, 104, G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16, 0),
    F12(105, 105, G16_B16R16_2PLANE_420_UNORM, 0),
    F12(107, 107, G8B8G8R8_422_UNORM, 0), F12(108, 108, G10X6B10X6G10X6R10X6_422_UNORM_4PACK16, 0),
    F12(109, 109, G16B16G16R16_422_UNORM, 0), F12(115, 115, A4R4G4B4_UNORM_PACK16, 2),
    F12(130, 130, G8_B8R8_2PLANE_422_UNORM, 0), F12(191, 191, R4G4B4A4_UNORM_PACK16, 2),
};
#undef F12
#undef BASE12
#undef BC12
enum { FORMAT_COUNT12 = sizeof(surface_formats12) / sizeof(*surface_formats12) };

static inline VkFormat dxgi_format12(uint32_t format) {
    return format < FORMAT_COUNT12 ? surface_formats12[format].vk : VK_FORMAT_UNDEFINED;
}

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

// Color formats of D3D11 attachments that no D3D12 capability bit describes.
static const VkFormat more_colors[] = {
    VK_FORMAT_R8G8B8A8_UNORM, VK_FORMAT_B8G8R8A8_UNORM, VK_FORMAT_R8G8B8A8_SRGB,
    VK_FORMAT_R16G16B16A16_SFLOAT, VK_FORMAT_B8G8R8A8_SRGB, VK_FORMAT_R8G8B8A8_SNORM,
    VK_FORMAT_R16G16B16A16_SNORM, VK_FORMAT_R16G16_SNORM, VK_FORMAT_R8G8_SNORM,
    VK_FORMAT_R16_SNORM, VK_FORMAT_R8_SNORM, VK_FORMAT_R32_UINT};
enum { MORE_COLORS = sizeof(more_colors) / sizeof(*more_colors),
       COLOR_FORMATS = MORE_COLORS + EXTRA_COLORS12 };

static unsigned color_index(VkFormat format) {
    for (unsigned i = 0; i < MORE_COLORS; ++i)
        if (more_colors[i] == format)
            return i;
    return MORE_COLORS + extra_color12(format);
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

// The image behind a D3D11 depth format, when the device has one, and what it can do when a shader reads it too.
enum { DEPTH_FORMATS11 = 4 };
typedef struct {
    VkFormat format;
    VkSampleCountFlags counts;
    VkExtent2D extent;
} Depth11;

typedef struct {
    VkPhysicalDevice physical;
    uint32_t family;
    AdapterInfo info;
    VkQueueFlags queue_flags;
    VkPipelineStageFlags shader_stages;
    VkPhysicalDeviceLimits limits;
    VkDeviceSize max_allocation_size;
    uint32_t heap_count, dedicated_mask;
    VkBool32 has_memory_budget;
    VkDeviceSize heap_sizes[VK_MAX_MEMORY_HEAPS];
    atomic_uint_fast64_t resident[VK_MAX_MEMORY_HEAPS];
    VkBool32 storage_rgba8, pixel_store11, color11[2], depth12, depth_linear12;
    Depth11 depths11[DEPTH_FORMATS11];
    VkExtent2D rgba16_extent11, d32s8_extent12;
    VkImageFormatProperties msaa_limits12[MSAA_FORMATS], r8_uint_limits12;
    VkImageFormatProperties array_storage_limits12[ARRAY_STORAGE_FORMATS12];
    VkBool32 blit_bgra12, unblit_bgra12;
    VkFormat d24_format12;
    uint32_t timestamp_bits;
    uint64_t d3d12, extended_colors12;
    float timestamp_ns, max_lod_bias, max_anisotropy;
    VkBool32 bc, cube_array, tessellation;
    uint8_t decode_bc[FORMAT_COUNT12];
    VkFormat sampled_planes[3][2];
    uint32_t bgra_vertex12;
} Adapter;

// Keep the DXGI family for views and copies. The render pass and image must
// agree on the physical depth/stencil format throughout the device lifetime.
static inline VkFormat attachment_format12(const Adapter *adapter, uint32_t format) {
    return format == 44 || format == 45 ? adapter->d24_format12 : dxgi_format12(format);
}

// A driver's compression bit does not describe the legal views of a
// mutable image. Decide per format, including the linear and sRGB pair.
// A resource keeps its DXGI layout for guest copies and descriptor checks.
static int sampled_format12(VkPhysicalDevice physical, VkFormat vk) {
    VkFormatProperties p;
    black_format_properties(physical, vk, &p);
    return !!(p.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT);
}

static void select_storage12(Adapter *a, int software) {
    for (unsigned i = 0; i < FORMAT_COUNT12; ++i) {
        SurfaceFormat12 f = surface_formats12[i];
        if (f.dim != 4 || f.primary != i)
            continue;
        int decode = !a->bc || !sampled_format12(a->physical, f.vk);
        // Software ICDs can sample the base format despite an sRGB view.
        // Choose the same representation for every member of the family
        // so copies between typeless and typed resources remain legal.
        if (software && (f.vk == VK_FORMAT_BC1_RGBA_SRGB_BLOCK || f.vk == VK_FORMAT_BC2_SRGB_BLOCK ||
                         f.vk == VK_FORMAT_BC3_SRGB_BLOCK || f.vk == VK_FORMAT_BC7_SRGB_BLOCK))
            decode = 1;
        if (decode)
            for (unsigned j = f.family; j <= f.family + 2u; ++j)
                a->decode_bc[j] = 1;
    }
    static const VkFormat planes[][2] = {
        {VK_FORMAT_R8_UNORM, VK_FORMAT_R8G8_UNORM},
        {VK_FORMAT_R10X6_UNORM_PACK16, VK_FORMAT_R10X6G10X6_UNORM_2PACK16},
        {VK_FORMAT_R16_UNORM, VK_FORMAT_R16G16_UNORM},
    };
    for (unsigned i = 0; i < 3; ++i)
        if (sampled_format12(a->physical, planes[i][0]) && sampled_format12(a->physical, planes[i][1])) {
            a->sampled_planes[i][0] = planes[i][0];
            a->sampled_planes[i][1] = planes[i][1];
        }
}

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

static void check_depth11(Adapter *adapter, unsigned i, VkFormat format) {
    const VkFormatFeatureFlags attachment = VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT |
                                            VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    VkFormatProperties support;
    black_format_properties(adapter->physical, format, &support);
    if ((support.optimalTilingFeatures & attachment) != attachment)
        return;
    Depth11 *depth = &adapter->depths11[i];
    depth->format = format;
    VkImageFormatProperties image;
    if (!(support.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT) ||
        black_image_properties(adapter->physical, format, VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL,
            VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
            VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT, 0, &image) != VK_SUCCESS ||
        !(image.sampleCounts & VK_SAMPLE_COUNT_1_BIT))
        return;
    const VkPhysicalDeviceLimits *limits = &adapter->limits;
    depth->counts = image.sampleCounts & limits->framebufferDepthSampleCounts &
                    limits->framebufferStencilSampleCounts & limits->sampledImageDepthSampleCounts;
    depth->extent = (VkExtent2D){image.maxExtent.width, image.maxExtent.height};
}

static void check_msaa12(Adapter *adapter, unsigned i) {
    VkSampleCountFlags counts = i == MSAA_DEPTH ? adapter->limits.framebufferDepthSampleCounts
                                                : adapter->limits.framebufferColorSampleCounts;
    VkImageFormatProperties *limits = &adapter->msaa_limits12[i];
    if ((counts & VK_SAMPLE_COUNT_4_BIT) &&
        black_image_properties(adapter->physical, msaa_formats12[i].format,
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, msaa_formats12[i].usage, 0, limits) == VK_SUCCESS &&
        (limits->sampleCounts & VK_SAMPLE_COUNT_4_BIT))
        adapter->d3d12 |= msaa_formats12[i].bit;
}

// The catalog outlives its GPUs. DXGI can read residency while a submission
// owns the graphics device, without inspecting any of its mutable state.
static inline void account_memory12(Adapter *a, uint32_t heap, int64_t delta) {
    atomic_fetch_add_explicit(&a->resident[heap], (uint64_t)delta, memory_order_relaxed);
}

static int supports_budget(VkPhysicalDevice physical) {
    uint32_t count = 0;
    if (vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL) || !count)
        return 0;
    VkExtensionProperties *ext = calloc(count, sizeof(*ext));
    if (!ext)
        return 0;
    int found = 0;
    if (!vkEnumerateDeviceExtensionProperties(physical, NULL, &count, ext)) {
        for (uint32_t i = 0; i < count; ++i) {
            if (!strcmp(ext[i].extensionName, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME)) {
                found = 1;
                break;
            }
        }
    }
    free(ext);
    return found;
}

static void adapter_memory(const Adapter *a, uint32_t segment, uint64_t out[2]) {
    VkPhysicalDeviceMemoryBudgetPropertiesEXT status = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT};
    if (a->has_memory_budget) {
        VkPhysicalDeviceMemoryProperties2 memory = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2, .pNext = &status};
        vkGetPhysicalDeviceMemoryProperties2(a->physical, &memory);
    }
    out[0] = out[1] = 0;
    for (uint32_t i = 0; i < a->heap_count; ++i) {
        // Integrated adapters expose all shared memory in the local segment.
        uint32_t group = a->dedicated_mask && !(a->dedicated_mask & (1u << i));
        if (group != segment || !a->heap_sizes[i])
            continue;
        uint64_t limit = a->heap_sizes[i];
        if (a->has_memory_budget && status.heapBudget[i] < limit)
            limit = status.heapBudget[i];
        uint64_t resident = atomic_load_explicit(&a->resident[i], memory_order_relaxed);
        // heapUsage already includes our pools, but may lag a recent allocation.
        out[0] += limit;
        out[1] += status.heapUsage[i] > resident ? status.heapUsage[i] : resident;
    }
}

static inline uint64_t local_budget12(const Adapter *a) {
    uint64_t bytes[2];
    adapter_memory(a, 0, bytes);
    return bytes[0];
}

void black_catalog_memory(const Catalog *catalog, uint32_t index, uint32_t segment, uint64_t out[2]) {
    adapter_memory(&catalog->items[index], segment, out);
}

static void adapter_info(Adapter *adapter, const VkPhysicalDeviceProperties *props, int api11) {
    VkPhysicalDevice physical = adapter->physical;
    AdapterInfo *info = &adapter->info;
    snprintf(info->name, sizeof(info->name), "%s", props->deviceName);
    info->vendor = props->vendorID;
    info->device = props->deviceID;
    info->driver = props->driverVersion;
    adapter->timestamp_ns = props->limits.timestampPeriod;
    VkPhysicalDeviceMemoryProperties memory;
    vkGetPhysicalDeviceMemoryProperties(physical, &memory);
    if (api11 && props->apiVersion >= VK_API_VERSION_1_1) {
        VkPhysicalDeviceMaintenance3Properties maintenance = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_3_PROPERTIES};
        VkPhysicalDeviceProperties2 properties = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &maintenance};
        vkGetPhysicalDeviceProperties2(physical, &properties);
        adapter->max_allocation_size = maintenance.maxMemoryAllocationSize;
        adapter->has_memory_budget = !black_adreno_profile() && supports_budget(physical);
    }
    adapter->heap_count = memory.memoryHeapCount;
    // Protected or tile-only heaps cannot back ordinary D3D resources.
    uint32_t usable = 0;
    for (uint32_t i = 0; i < memory.memoryTypeCount; ++i) {
        VkMemoryType type = memory.memoryTypes[i];
        if (!(type.propertyFlags & (VK_MEMORY_PROPERTY_PROTECTED_BIT |
                                    VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT)))
            usable |= 1u << type.heapIndex;
    }
    VkDeviceSize remaining = UINT64_MAX;
    black_profile_memory(&adapter->max_allocation_size, &remaining);
    // UMA device-local heaps are shared RAM, not dedicated video memory.
    for (uint32_t i = 0; i < memory.memoryHeapCount; ++i) {
        atomic_init(&adapter->resident[i], 0);
        if (!(usable & (1u << i)))
            continue;
        VkMemoryHeap heap = memory.memoryHeaps[i];
        if (heap.size > remaining)
            heap.size = remaining;
        remaining -= heap.size;
        adapter->heap_sizes[i] = heap.size;
        if (props->deviceType == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU &&
            (heap.flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT)) {
            adapter->dedicated_mask |= 1u << i;
            info->dedicated += heap.size;
        } else {
            info->shared += heap.size;
        }
    }
    VkPhysicalDeviceFeatures features;
    vkGetPhysicalDeviceFeatures(physical, &features);
    black_profile_features(&features);
    adapter->max_lod_bias = props->limits.maxSamplerLodBias;
    adapter->max_anisotropy = features.samplerAnisotropy ? props->limits.maxSamplerAnisotropy : 0;
    adapter->bc = features.textureCompressionBC;
    select_storage12(adapter, props->deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU);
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
    black_format_properties(physical, VK_FORMAT_R8G8B8A8_UNORM, &format);
    if (format.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT)
        adapter->bgra_vertex12 = 28;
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
    if (adapter->tessellation)
        adapter->shader_stages |= VK_PIPELINE_STAGE_TESSELLATION_CONTROL_SHADER_BIT |
                                  VK_PIPELINE_STAGE_TESSELLATION_EVALUATION_SHADER_BIT;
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
    black_format_properties(physical, VK_FORMAT_B8G8R8A8_UNORM, &format);
    if (format.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT)
        adapter->bgra_vertex12 = 87;
    adapter->blit_bgra12 = (flags & VK_FORMAT_FEATURE_BLIT_DST_BIT) &&
                           (format.optimalTilingFeatures & VK_FORMAT_FEATURE_BLIT_SRC_BIT);
    adapter->unblit_bgra12 = (flags & VK_FORMAT_FEATURE_BLIT_SRC_BIT) &&
                             (format.optimalTilingFeatures & VK_FORMAT_FEATURE_BLIT_DST_BIT);
    if ((format.optimalTilingFeatures & color) == color)
        check_msaa12(adapter, MSAA_BGRA);
    if ((format.optimalTilingFeatures & rgba) == rgba)
        adapter->d3d12 |= 32;
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= 64;
    black_format_properties(physical, VK_FORMAT_R8G8B8A8_SRGB, &format);
    adapter->color11[1] = (format.optimalTilingFeatures & color) == color;
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= 128;
    black_format_properties(physical, VK_FORMAT_B8G8R8A8_SRGB, &format);
    if ((format.optimalTilingFeatures & sample) == sample)
        adapter->d3d12 |= 256;
    black_format_properties(physical, VK_FORMAT_D32_SFLOAT_S8_UINT, &format);
    const VkFormatFeatureFlags depth = VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT |
                                       VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    VkImageFormatProperties d32s8;
    if ((format.optimalTilingFeatures & depth) == depth &&
        black_image_properties(physical, VK_FORMAT_D32_SFLOAT_S8_UINT,
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL,
            VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT,
            0, &d32s8) == VK_SUCCESS && (d32s8.sampleCounts & VK_SAMPLE_COUNT_1_BIT)) {
        adapter->d3d12 |= D32S8_TARGET12;
        adapter->d32s8_extent12 = (VkExtent2D){d32s8.maxExtent.width, d32s8.maxExtent.height};
    }
    check_depth11(adapter, 0, VK_FORMAT_D32_SFLOAT_S8_UINT);
    black_format_properties(physical, VK_FORMAT_D24_UNORM_S8_UINT, &format);
    // Pick one physical D24 family for both attachment-only and sampled
    // images so a single PSO can bind either without changing the render pass.
    VkFormatFeatureFlags sampled_depth = depth | VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
    if ((format.optimalTilingFeatures & sampled_depth) == sampled_depth ||
        ((format.optimalTilingFeatures & depth) == depth && !adapter->depths11[0].counts))
        adapter->d24_format12 = VK_FORMAT_D24_UNORM_S8_UINT;
    else if (adapter->d3d12 & D32S8_TARGET12)
        adapter->d24_format12 = VK_FORMAT_D32_SFLOAT_S8_UINT;
    if (adapter->d24_format12)
        check_depth11(adapter, 1, adapter->d24_format12);
    check_depth11(adapter, 2, VK_FORMAT_D32_SFLOAT);
    check_depth11(adapter, 3, VK_FORMAT_D16_UNORM);
    black_format_properties(physical, VK_FORMAT_D32_SFLOAT, &format);
    adapter->depth12 = (format.optimalTilingFeatures & depth) == depth;
    if (adapter->depth12)
        check_msaa12(adapter, MSAA_DEPTH);
    if (adapter->depth12 && (format.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT)) {
        adapter->d3d12 |= 1024;
        adapter->depth_linear12 =
            (format.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT) != 0;
    }
    black_format_properties(physical, VK_FORMAT_R16G16B16A16_SFLOAT, &format);
    VkImageFormatProperties hdr;
    if ((format.optimalTilingFeatures & (color | sample)) == (color | sample) &&
        black_image_properties(physical, VK_FORMAT_R16G16B16A16_SFLOAT,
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
        black_format_properties(physical, caps->vk, &format);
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
        black_format_properties(physical, vk, &format);
        if ((format.optimalTilingFeatures & required) == required &&
            black_image_properties(physical, vk, VK_IMAGE_TYPE_2D,
                VK_IMAGE_TILING_OPTIMAL, array_storage_usage12, 0, props) == VK_SUCCESS &&
            (props->sampleCounts & VK_SAMPLE_COUNT_1_BIT) && props->maxArrayLayers > 1)
            adapter->d3d12 |= ARRAY_STORAGE12(i);
    }
    black_format_properties(physical, VK_FORMAT_R8_UINT, &format);
    if ((format.optimalTilingFeatures & storage) == storage &&
        black_image_properties(physical, VK_FORMAT_R8_UINT, VK_IMAGE_TYPE_2D,
            VK_IMAGE_TILING_OPTIMAL, r8_uint_usage12, 0, &adapter->r8_uint_limits12) == VK_SUCCESS &&
        (adapter->r8_uint_limits12.sampleCounts & VK_SAMPLE_COUNT_1_BIT))
        adapter->d3d12 |= R8_UINT_STORAGE12;
    if (props->deviceType == VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU) {
        VkMemoryPropertyFlags shared = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT |
                                       VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT;
        for (uint32_t i = 0; i < memory.memoryTypeCount; ++i)
            if ((memory.memoryTypes[i].propertyFlags & shared) == shared)
                adapter->d3d12 |= UMA12;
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
        app.apiVersion = api < VK_API_VERSION_1_2 ? api : VK_API_VERSION_1_2;
        catalog->api11 = 1;
        instance.pApplicationInfo = &app;
    }
#ifdef BLACK_QUERY_WSI
    const char *wsi[] = {VK_KHR_SURFACE_EXTENSION_NAME, VK_KHR_ANDROID_SURFACE_EXTENSION_NAME};
    instance.enabledExtensionCount = 2;
    instance.ppEnabledExtensionNames = wsi;
#endif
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
        if (props.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU) {
            // Prefer hardware. An isolated software ICD also lets the host
            // exercise Android's fallback paths under the validation layers.
            if (count > 1)
                continue;
#ifndef __ANDROID__
            const char *software = getenv("BLACK_VULKAN_SOFTWARE");
            if (!software || strcmp(software, "1"))
                continue;
#endif
        }
        Adapter *item = &catalog->items[catalog->count];
        int found = graphics_queue(devices[i], item);
        if (found < 0) {
            rc = VK_ERROR_OUT_OF_HOST_MEMORY;
            break;
        }
        if (!found)
            continue;
        item->physical = devices[i];
        black_profile_limits(&props.limits);
        adapter_info(item, &props, catalog->api11);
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
