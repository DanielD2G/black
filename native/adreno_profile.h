#pragma once

#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

// Intersect the host with check-vulkan-caps on Adreno 840 (driver 0x8034a034).
// Never enable an extension or a format the host driver did not report.
static inline int black_adreno_profile(void) {
#ifdef __APPLE__
    const char *name = getenv("BLACK_VULKAN_PROFILE");
    return name && strcmp(name, "adreno840") == 0;
#else
    return 0;
#endif
}

// DXGI formats with identical driver masks share a branch. Missing formats
// have no usable features. Keep buffer (including vertex) support independent
// from image tiling support, in particular for three-component formats.
static inline VkFormatProperties black_adreno_format(VkFormat format) {
    switch (format) {
    case VK_FORMAT_R32G32B32A32_SFLOAT:
    case VK_FORMAT_R16G16B16A16_SNORM:
    case VK_FORMAT_R32G32_SFLOAT:
    case VK_FORMAT_R16G16_SNORM:
        return (VkFormatProperties){0x8001dd83u, 0x8001dd83u, 0xa0000058u};
    case VK_FORMAT_R32G32B32A32_UINT:
    case VK_FORMAT_R32G32B32A32_SINT:
    case VK_FORMAT_R16G16B16A16_UINT:
    case VK_FORMAT_R16G16B16A16_SINT:
    case VK_FORMAT_R32G32_UINT:
    case VK_FORMAT_R32G32_SINT:
    case VK_FORMAT_A2B10G10R10_UINT_PACK32:
    case VK_FORMAT_R8G8B8A8_UINT:
    case VK_FORMAT_R8G8B8A8_SINT:
    case VK_FORMAT_R16G16_UINT:
    case VK_FORMAT_R16G16_SINT:
    case VK_FORMAT_R8G8_UINT:
    case VK_FORMAT_R8G8_SINT:
    case VK_FORMAT_R16_UINT:
    case VK_FORMAT_R16_SINT:
    case VK_FORMAT_R8_SINT:
        return (VkFormatProperties){0x8001cc83u, 0x8001cc83u, 0x80000058u};
    case VK_FORMAT_R32G32B32_SFLOAT:
        return (VkFormatProperties){0x0u, 0x0u, 0x20000048u};
    case VK_FORMAT_R32G32B32_UINT:
    case VK_FORMAT_R32G32B32_SINT:
        return (VkFormatProperties){0x0u, 0x0u, 0x48u};
    case VK_FORMAT_R16G16B16A16_SFLOAT:
    case VK_FORMAT_R8G8B8A8_SNORM:
    case VK_FORMAT_R16G16_SFLOAT:
    case VK_FORMAT_R8G8_SNORM:
        return (VkFormatProperties){0x8001fd83u, 0x8001fd83u, 0xa0000058u};
    case VK_FORMAT_R16G16B16A16_UNORM:
    case VK_FORMAT_R16G16_UNORM:
    case VK_FORMAT_R16_UNORM:
    case VK_FORMAT_R16_SNORM:
        return (VkFormatProperties){0x8001dd83u, 0x8001dd83u, 0x80000058u};
    case VK_FORMAT_D32_SFLOAT_S8_UINT:
        return (VkFormatProperties){0x0u, 0x1c601u, 0x0u};
    case VK_FORMAT_A2B10G10R10_UNORM_PACK32:
    case VK_FORMAT_B10G11R11_UFLOAT_PACK32:
    case VK_FORMAT_R16_SFLOAT:
    case VK_FORMAT_R8_UNORM:
    case VK_FORMAT_R8_SNORM:
    case VK_FORMAT_B8G8R8A8_UNORM:
        return (VkFormatProperties){0x8001fd83u, 0x8001fd83u, 0x80000058u};
    case VK_FORMAT_R8G8B8A8_UNORM:
        return (VkFormatProperties){0x800ffd83u, 0x800ffd83u, 0x80000058u};
    case VK_FORMAT_R8G8B8A8_SRGB:
    case VK_FORMAT_B8G8R8A8_SRGB:
    case VK_FORMAT_A4B4G4R4_UNORM_PACK16:
        return (VkFormatProperties){0x1fd81u, 0x1fd81u, 0x8u};
    case VK_FORMAT_R32_SFLOAT:
        return (VkFormatProperties){0x8001dd87u, 0x8001dd87u, 0x80000078u};
    case VK_FORMAT_D32_SFLOAT:
    case VK_FORMAT_D16_UNORM:
        return (VkFormatProperties){0x80000002u, 0x8001f603u, 0x0u};
    case VK_FORMAT_R32_UINT:
    case VK_FORMAT_R32_SINT:
        return (VkFormatProperties){0x8001cc87u, 0x8001cc87u, 0x80000078u};
    case VK_FORMAT_D24_UNORM_S8_UINT:
        return (VkFormatProperties){0x0u, 0x1f601u, 0x0u};
    case VK_FORMAT_R8G8_UNORM:
        return (VkFormatProperties){0x8101fd83u, 0x8101fd83u, 0x80000058u};
    case VK_FORMAT_R8_UINT:
        return (VkFormatProperties){0xc001cc83u, 0xc001cc83u, 0x80000058u};
    case VK_FORMAT_E5B9G9R9_UFLOAT_PACK32:
    case VK_FORMAT_R5G6B5_UNORM_PACK16:
    case VK_FORMAT_A1R5G5B5_UNORM_PACK16:
    case VK_FORMAT_A4R4G4B4_UNORM_PACK16:
    case VK_FORMAT_R4G4B4A4_UNORM_PACK16:
        return (VkFormatProperties){0x1fd81u, 0x1fd81u, 0x0u};
    case VK_FORMAT_B8G8R8G8_422_UNORM:
    case VK_FORMAT_G8B8G8R8_422_UNORM:
        return (VkFormatProperties){0x3e001u, 0x3e001u, 0x0u};
    case VK_FORMAT_BC1_RGBA_UNORM_BLOCK:
    case VK_FORMAT_BC2_UNORM_BLOCK:
    case VK_FORMAT_BC3_UNORM_BLOCK:
    case VK_FORMAT_BC4_UNORM_BLOCK:
    case VK_FORMAT_BC4_SNORM_BLOCK:
    case VK_FORMAT_BC5_UNORM_BLOCK:
    case VK_FORMAT_BC5_SNORM_BLOCK:
    case VK_FORMAT_BC6H_UFLOAT_BLOCK:
    case VK_FORMAT_BC6H_SFLOAT_BLOCK:
    case VK_FORMAT_BC7_UNORM_BLOCK:
        return (VkFormatProperties){0x1f401u, 0x1f401u, 0x8u};
    case VK_FORMAT_BC1_RGBA_SRGB_BLOCK:
    case VK_FORMAT_BC2_SRGB_BLOCK:
    case VK_FORMAT_BC3_SRGB_BLOCK:
    case VK_FORMAT_BC7_SRGB_BLOCK:
        return (VkFormatProperties){0x1f401u, 0x1f401u, 0x0u};
    case VK_FORMAT_G8_B8R8_2PLANE_420_UNORM:
    case VK_FORMAT_G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16:
        return (VkFormatProperties){0xcff001u, 0xcff001u, 0x0u};
    case VK_FORMAT_G16_B16R16_2PLANE_420_UNORM:
        return (VkFormatProperties){0x400000u, 0x400000u, 0x0u};
    default:
        return (VkFormatProperties){0};
    }
}

static inline void black_format_properties(VkPhysicalDevice physical, VkFormat format,
                                           VkFormatProperties *props) {
    vkGetPhysicalDeviceFormatProperties(physical, format, props);
    if (!black_adreno_profile())
        return;
    VkFormatProperties mask = black_adreno_format(format);
    props->optimalTilingFeatures &= mask.optimalTilingFeatures;
    props->linearTilingFeatures &= mask.linearTilingFeatures;
    props->bufferFeatures &= mask.bufferFeatures;
}

static inline VkResult black_image_properties(VkPhysicalDevice physical, VkFormat format,
        VkImageType type, VkImageTiling tiling, VkImageUsageFlags usage, VkImageCreateFlags flags,
        VkImageFormatProperties *props) {
    VkResult result = vkGetPhysicalDeviceImageFormatProperties(physical, format, type, tiling,
                                                               usage, flags, props);
    if (result != VK_SUCCESS || !black_adreno_profile())
        return result;
    VkFormatProperties mask = black_adreno_format(format);
    VkFormatFeatureFlags features = tiling == VK_IMAGE_TILING_LINEAR ?
                                    mask.linearTilingFeatures : mask.optimalTilingFeatures;
    VkFormatFeatureFlags need = 0;
    if (usage & VK_IMAGE_USAGE_TRANSFER_SRC_BIT) need |= VK_FORMAT_FEATURE_TRANSFER_SRC_BIT;
    if (usage & VK_IMAGE_USAGE_TRANSFER_DST_BIT) need |= VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    if (usage & VK_IMAGE_USAGE_SAMPLED_BIT) need |= VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
    if (usage & VK_IMAGE_USAGE_STORAGE_BIT) need |= VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT;
    if (usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) need |= VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT;
    if (usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)
        need |= VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT;
    if (!features || (features & need) != need)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t extent = type == VK_IMAGE_TYPE_3D ? 2048 : 16384;
    if (props->maxExtent.width > extent) props->maxExtent.width = extent;
    if (props->maxExtent.height > extent) props->maxExtent.height = extent;
    if (props->maxExtent.depth > extent) props->maxExtent.depth = extent;
    if (props->maxArrayLayers > 2048) props->maxArrayLayers = 2048;
    uint32_t mips = type == VK_IMAGE_TYPE_3D ? 12 : 15;
    if (props->maxMipLevels > mips) props->maxMipLevels = mips;
    props->sampleCounts &= usage & VK_IMAGE_USAGE_STORAGE_BIT ? 1u : 7u;
    return props->sampleCounts ? VK_SUCCESS : VK_ERROR_FORMAT_NOT_SUPPORTED;
}

// Some internal render targets do not need a size query on actual hardware.
// Enforce the same intersection at creation for those paths as well.
static inline VkResult black_create_image(VkPhysicalDevice physical, VkDevice device,
                                          const VkImageCreateInfo *info, VkImage *out) {
    if (black_adreno_profile()) {
        VkImageFormatProperties props;
        VkResult rc = black_image_properties(physical, info->format, info->imageType, info->tiling,
                                              info->usage, info->flags, &props);
        if (rc != VK_SUCCESS)
            return rc;
        if (info->extent.width > props.maxExtent.width || info->extent.height > props.maxExtent.height ||
            info->extent.depth > props.maxExtent.depth || info->arrayLayers > props.maxArrayLayers ||
            info->mipLevels > props.maxMipLevels || !(props.sampleCounts & info->samples))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    return vkCreateImage(device, info, NULL, out);
}

static inline void black_profile_features(VkPhysicalDeviceFeatures *f) {
    if (!black_adreno_profile())
        return;
    f->shaderStorageImageMultisample = VK_FALSE;
    f->shaderFloat64 = VK_FALSE;
    f->sparseResidencyImage3D = VK_FALSE;
}

static inline void black_profile_subgroups(VkPhysicalDeviceSubgroupProperties *p) {
    if (!black_adreno_profile())
        return;
    p->supportedStages &= 0xf0;
    p->supportedOperations &= 0x6ff;
    p->quadOperationsInAllStages = VK_FALSE;
}

// maxMemoryAllocationCount is UINT32_MAX, so the host count always wins.
// Only heap 0 admits ordinary resources. Heap 1 (4294963200 bytes) is
// protected and heap 2 (14929920 bytes) is exclusively lazy tile memory.
static inline void black_profile_memory(VkDeviceSize *allocation, VkDeviceSize *capacity) {
    if (!black_adreno_profile())
        return;
    if (!*allocation || *allocation > 1073741824ull)
        *allocation = 1073741824ull;
    *capacity = 11763838976ull;
}

static inline void black_profile_limits(VkPhysicalDeviceLimits *limits) {
    if (!black_adreno_profile())
        return;
#define CAP(field, value) do { if (limits->field > (value)) limits->field = (value); } while (0)
    CAP(maxImageDimension1D, 16384);
    CAP(maxImageDimension2D, 16384);
    CAP(maxImageDimension3D, 2048);
    CAP(maxImageDimensionCube, 16384);
    CAP(maxFramebufferWidth, 16384);
    CAP(maxFramebufferHeight, 16384);
    CAP(maxFramebufferLayers, 2048);
    limits->framebufferColorSampleCounts &= 7;
    limits->framebufferDepthSampleCounts &= 7;
    limits->framebufferStencilSampleCounts &= 7;
    limits->storageImageSampleCounts &= 1;
    CAP(maxComputeSharedMemorySize, 32768);
    for (unsigned i = 0; i < 3; ++i) {
        CAP(maxComputeWorkGroupSize[i], 1024);
        CAP(maxComputeWorkGroupCount[i], 65535);
    }
    CAP(maxTessellationGenerationLevel, 64);
    CAP(maxTessellationPatchSize, 32);
    CAP(maxTessellationControlPerVertexInputComponents, 128);
    CAP(maxTessellationControlPerVertexOutputComponents, 128);
    CAP(maxTessellationControlPerPatchOutputComponents, 120);
    CAP(maxTessellationControlTotalOutputComponents, 4096);
    CAP(maxTessellationEvaluationInputComponents, 128);
    CAP(maxTessellationEvaluationOutputComponents, 128);
    CAP(maxVertexInputAttributes, 32);
    CAP(maxVertexInputBindings, 32);
    CAP(maxVertexInputAttributeOffset, 4096);
    CAP(maxVertexInputBindingStride, 2048);
    CAP(maxVertexOutputComponents, 128);
    CAP(maxFragmentInputComponents, 112);
    CAP(maxFragmentOutputAttachments, 8);
    CAP(maxFragmentCombinedOutputResources, 33554440);
    CAP(maxViewports, 16);
    CAP(maxTexelBufferElements, 134217728);
    CAP(maxUniformBufferRange, 65536);
    CAP(maxStorageBufferRange, 2147483647);
    CAP(maxPushConstantsSize, 256);
    CAP(maxSamplerAllocationCount, 65536);
    CAP(maxSamplerAnisotropy, 16);
    if (limits->minTexelBufferOffsetAlignment < 64) limits->minTexelBufferOffsetAlignment = 64;
    if (limits->minUniformBufferOffsetAlignment < 256) limits->minUniformBufferOffsetAlignment = 256;
    if (limits->minStorageBufferOffsetAlignment < 64) limits->minStorageBufferOffsetAlignment = 64;
    CAP(maxImageArrayLayers, 2048);
    CAP(maxColorAttachments, 8);
    CAP(maxComputeWorkGroupInvocations, 1024);
    CAP(maxBoundDescriptorSets, 7);
    CAP(maxPerStageResources, 50331648);
    CAP(maxPerStageDescriptorSamplers, 16777216);
    CAP(maxPerStageDescriptorSampledImages, 16777216);
    CAP(maxPerStageDescriptorStorageImages, 16777216);
    CAP(maxPerStageDescriptorStorageBuffers, 16777216);
    CAP(maxPerStageDescriptorUniformBuffers, 16777216);
    CAP(maxDescriptorSetSamplers, 16777216);
    CAP(maxDescriptorSetSampledImages, 16777216);
    CAP(maxDescriptorSetStorageImages, 16777216);
    CAP(maxDescriptorSetStorageBuffers, 16777216);
    CAP(maxDescriptorSetUniformBuffers, 16777216);
}

static inline void black_profile_indexed(VkPhysicalDeviceDescriptorIndexingProperties *limits) {
    if (!black_adreno_profile())
        return;
    CAP(maxDescriptorSetUpdateAfterBindSamplers, 16777216);
    CAP(maxDescriptorSetUpdateAfterBindSampledImages, 16777216);
    CAP(maxDescriptorSetUpdateAfterBindStorageImages, 16777216);
    CAP(maxDescriptorSetUpdateAfterBindStorageBuffers, 16777216);
    CAP(maxDescriptorSetUpdateAfterBindUniformBuffers, 16777216);
    CAP(maxPerStageDescriptorUpdateAfterBindSamplers, 16777216);
    CAP(maxPerStageDescriptorUpdateAfterBindSampledImages, 16777216);
    CAP(maxPerStageDescriptorUpdateAfterBindStorageImages, 16777216);
    CAP(maxPerStageDescriptorUpdateAfterBindStorageBuffers, 16777216);
    CAP(maxPerStageDescriptorUpdateAfterBindUniformBuffers, 16777216);
    CAP(maxPerStageUpdateAfterBindResources, 50331648);
    CAP(maxUpdateAfterBindDescriptorsInAllPools, 83886088);
#undef CAP
}

// D3D shared storage is emitted as statically sized Workgroup variables.
// Resolve sizes from the module itself so an on-disk SPIR-V hit is subject to
// the same memory limit as a fresh translation. Ignore unrelated descriptors.
static inline int black_shared_fits(const uint32_t *words, size_t count, uint32_t limit) {
    if (!words || count < 5)
        return 0;
    const uint32_t bound = words[3];
    if (!bound || bound > 0x3fffff)
        return 0;
    uint32_t *sizes = calloc(bound, sizeof(uint32_t));
    if (!sizes)
        return 0;
    int fits = 1;
    for (size_t i = 5, n; i < count; i += n) {
        const uint32_t *w = words + i;
        n = w[0] >> 16;
        if (!n || n > count - i) {
            fits = 0;
            break;
        }
        unsigned op = w[0] & 65535;
        if (op == 54) // OpFunction
            break;
        if (n < 2)
            continue;
        if (w[1] >= bound) {
            if (op == 59) fits = 0;
            continue;
        }
        uint64_t size = 0;
        switch (op) {
        case 20: size = 4; break; // OpTypeBool
        case 21: case 22: // OpTypeInt, OpTypeFloat
            if (n >= 3) size = w[2] / 8;
            break;
        case 23: case 24: case 28: // OpTypeVector, OpTypeMatrix, OpTypeArray
            if (n == 4 && w[2] < bound && (op != 28 || w[3] < bound))
                size = (uint64_t)sizes[w[2]] * (op == 28 ? sizes[w[3]] : w[3]);
            break;
        case 30: // OpTypeStruct
            for (size_t j = 2; j < n; ++j) {
                if (w[j] >= bound || !sizes[w[j]]) {
                    size = 0;
                    break;
                }
                size += sizes[w[j]];
            }
            break;
        case 32: // OpTypePointer
            if (n == 4 && w[2] == 4 && w[3] < bound)
                size = sizes[w[3]];
            break;
        case 43: // OpConstant
            if (n == 4 && w[2] < bound)
                sizes[w[2]] = w[3];
            continue;
        case 59: // OpVariable
            if (n >= 4 && w[3] == 4) {
                if (!sizes[w[1]] || sizes[w[1]] > limit) {
                    fits = 0;
                    break;
                }
                limit -= sizes[w[1]];
            }
            continue;
        default:
            continue;
        }
        if (!fits)
            break;
        sizes[w[1]] = size > UINT32_MAX ? 0 : (uint32_t)size;
    }
    free(sizes);
    return fits;
}

// Black emits one entry point and decorates its user varyings directly.
// One Location occupies a four-component register, even for the arrayed
// input/output of a tessellation stage (the outer dimension is per vertex).
static inline int black_locations_fit(const VkPhysicalDeviceLimits *l, uint32_t model,
                                       const uint32_t *words, size_t count) {
    uint32_t in, out;
    switch (model) {
    case 0: in = l->maxVertexInputAttributes; out = l->maxVertexOutputComponents / 4; break;
    case 1: in = l->maxTessellationControlPerVertexInputComponents / 4;
            out = l->maxTessellationControlPerVertexOutputComponents / 4; break;
    case 2: in = l->maxTessellationEvaluationInputComponents / 4;
            out = l->maxTessellationEvaluationOutputComponents / 4; break;
    case 4: in = l->maxFragmentInputComponents / 4; out = l->maxFragmentOutputAttachments; break;
    default: return 1;
    }
    if (!words[3] || words[3] > 0x3fffff)
        return 0;
    // Zero is undecorated. The low byte stores Location + 1.
    uint16_t *slots = calloc(words[3], sizeof(*slots));
    if (!slots)
        return 0;
    int fits = 1;
    for (size_t i = 5, n; i < count; i += n) {
        const uint32_t *w = words + i;
        n = w[0] >> 16;
        if (!n || n > count - i) {
            fits = 0;
            break;
        }
        unsigned op = w[0] & 65535;
        if (op == 71 && n >= 3 && w[1] < words[3]) { // OpDecorate
            if (w[2] == 15)
                slots[w[1]] |= 256; // Patch
            if (w[2] == 30 && n == 4) {
                if (w[3] >= 255) {
                    fits = 0;
                    break;
                }
                slots[w[1]] |= w[3] + 1;
            }
        }
        if (op == 59 && n >= 4 && w[2] < words[3] && (w[3] == 1 || w[3] == 3)) {
            uint16_t slot = slots[w[2]];
            uint32_t limit = slot & 256 ? l->maxTessellationControlPerPatchOutputComponents / 4 :
                             w[3] == 1 ? in : out;
            if ((slot & 255) > limit) {
                fits = 0;
                break;
            }
        }
    }
    free(slots);
    return fits;
}

static inline int black_profile_shader(const VkPhysicalDeviceLimits *limits,
                                       const VkShaderModuleCreateInfo *info, int preserve32) {
    int profile = black_adreno_profile();
    if (!profile && preserve32)
        return 1;
    const uint32_t *words = info->pCode;
    size_t count = info->codeSize / 4;
    if (!words || count < 5 || info->codeSize % 4 || words[0] != 0x07230203)
        return 0;
    uint32_t model = UINT32_MAX;
    int locations = 0;
    size_t i = 5, n;
    for (; i < count; i += n) {
        const uint32_t *w = words + i;
        n = w[0] >> 16;
        if (!n || n > count - i)
            return 0;
        unsigned op = w[0] & 65535;
        if (op == 54)
            break;
        if (op == 16 && n == 4 && w[2] == 4459 && w[3] == 32 && !preserve32)
            return 0; // OpExecutionMode DenormPreserve 32
        if (!profile) {
            // The native path only needs the short execution-mode section.
            if (op >= 19 && op <= 39)
                return 1; // Type declarations follow all execution modes.
            continue;
        }
        if (op == 15 && n >= 4) // OpEntryPoint
            model = w[1];
        if (op == 16 && n == 4) { // OpExecutionMode
            if (w[2] == 26 && model == 1 && w[3] > limits->maxTessellationPatchSize)
                return 0; // TessellationControl OutputVertices
            if (w[2] == 35 && w[3] != 64)
                return 0; // Adreno subgroup size range is [64, 64].
        }
        if (op == 71 && n == 4 && w[2] == 30)
            locations = 1;
        // OpCapability Float64 or StorageImageMultisample
        if (op == 17 && n == 2 && (w[1] == 10 || w[1] == 27))
            return 0;
        // Halves in uniform buffers, push constants, inputs and outputs
        if (op == 17 && n == 2 && w[1] >= 4434 && w[1] <= 4436)
            return 0;
        if (op == 59 && n >= 4 && w[3] == 4)
            return black_shared_fits(words, count, limits->maxComputeSharedMemorySize);
    }
    return !locations || black_locations_fit(limits, model, words, i);
}
