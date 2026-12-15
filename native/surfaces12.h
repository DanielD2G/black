#pragma once
#include <math.h>

uint64_t black_gpu_extended_colors12(Gpu *g) { return g ? g->adapter->extended_colors12 : 0; }
uint32_t black_gpu_depth_supported12(Gpu *g) { return g && g->adapter->depth12; }

uint32_t black_d32_array_supported12(Gpu *g, uint32_t width, uint32_t height, uint32_t layers) {
    if (!black_gpu_depth_supported12(g) || !width || !height || !layers)
        return 0;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    VkImageFormatProperties props;
    const VkImageUsageFlags usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
                                    VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    return width <= limits->maxFramebufferWidth && height <= limits->maxFramebufferHeight &&
           layers <= limits->maxImageArrayLayers &&
           vkGetPhysicalDeviceImageFormatProperties(g->physical, VK_FORMAT_D32_SFLOAT,
               VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, usage, 0, &props) == VK_SUCCESS &&
           (props.sampleCounts & VK_SAMPLE_COUNT_1_BIT) && width <= props.maxExtent.width &&
           height <= props.maxExtent.height && layers <= props.maxArrayLayers &&
           (uint64_t)width * height * layers * 4 <= props.maxResourceSize;
}

uint32_t black_color_array_supported12(Gpu *g, uint32_t width, uint32_t height,
                                       uint32_t layers, uint32_t format, uint32_t flags) {
    if (!g || !width || !height || width > 4096 || height > 4096 || !layers || layers > 2048 ||
        (format != 2 && format != 10) || (flags != 1 && flags != 5))
        return 0;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    VkImageFormatProperties props;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT |
                              VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (flags & 4)
        usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    VkFormat vk = format == 2 ? VK_FORMAT_R32G32B32A32_SFLOAT : VK_FORMAT_R16G16B16A16_SFLOAT;
    return width <= limits->maxFramebufferWidth && height <= limits->maxFramebufferHeight &&
           layers <= limits->maxImageArrayLayers &&
           vkGetPhysicalDeviceImageFormatProperties(g->physical, vk, VK_IMAGE_TYPE_2D,
               VK_IMAGE_TILING_OPTIMAL, usage, 0, &props) == VK_SUCCESS &&
           (props.sampleCounts & VK_SAMPLE_COUNT_1_BIT) && width <= props.maxExtent.width &&
           height <= props.maxExtent.height && layers <= props.maxArrayLayers &&
           (uint64_t)width * height * layers * (format == 2 ? 16 : 8) <= props.maxResourceSize;
}

typedef struct {
    uint8_t primary, alternate;
    uint16_t sample_bit;
} SurfaceFormat12;

#define VIEWS12(base, a, b, bit) [base] = {a, b, bit}, [a] = {a, 0, bit}, [b] = {b, 0, bit}
static const SurfaceFormat12 surface_formats12[] = {
    [2] = {2, 0, 0}, [3] = {3, 0, 0}, [4] = {4, 0, 0},
    [9] = {10, 0, 0}, [10] = {10, 0, 0}, [11] = {11, 0, 0},
    [16] = {16, 0, 0}, [24] = {24, 0, 0}, [56] = {56, 0, 0},
    [26] = {26, 0, 0},
    VIEWS12(27, 28, 29, 0),
    VIEWS12(90, 87, 91, 0),
    [39] = {41, 0, 0}, [41] = {41, 0, 0},
    [60] = {61, 0, 1}, [61] = {61, 0, 1}, [62] = {62, 0, 0},
    [48] = {49, 0, 2}, [49] = {49, 0, 2},
    VIEWS12(70, 71, 72, 1 << 2),
    VIEWS12(73, 74, 75, 1 << 3),
    VIEWS12(76, 77, 78, 1 << 4),
    VIEWS12(79, 80, 81, 1 << 5),
    VIEWS12(82, 83, 84, 1 << 6),
    VIEWS12(94, 95, 96, 1 << 7),
    VIEWS12(97, 98, 99, 1 << 8),
    VIEWS12(33, 34, 35, 1 << 9),
    [53] = {54, 0, 1 << 10}, [54] = {54, 0, 1 << 10},
};
#undef VIEWS12

static int sample_image12(Gpu *g, uint32_t format) {
    VkImageFormatProperties *limits = &g->mip_limits12[format];
    if (limits->maxMipLevels)
        return 1;
    SurfaceFormat12 f = surface_formats12[format];
    VkImageCreateFlags flags = f.alternate ? VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0;
    const VkImageUsageFlags usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                                    VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    return black_gpu_sample_layout(g, f.primary).bytes &&
           (!f.alternate || black_gpu_sample_layout(g, f.alternate).bytes) &&
           vkGetPhysicalDeviceImageFormatProperties(g->physical, sample_formats[f.primary].vk,
               VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, usage, flags, limits) == VK_SUCCESS;
}

uint32_t black_gpu_sample_formats12(Gpu *g) {
    if (!g)
        return 0;
    if (!g->samples_checked12) {
        for (unsigned i = 0; i < sizeof(surface_formats12) / sizeof(*surface_formats12); ++i) {
            SurfaceFormat12 f = surface_formats12[i];
            if (!f.sample_bit || f.primary == i || !sample_image12(g, f.primary))
                continue;
            if (f.alternate && (!sample_image12(g, f.alternate) || !sample_image12(g, i)))
                continue;
            g->sample_formats12 |= f.sample_bit;
        }
        g->samples_checked12 = 1;
    }
    return g->sample_formats12;
}

static int compatible_view12(uint32_t base, uint32_t view) {
    SurfaceFormat12 f = surface_formats12[base];
    return view && (f.primary == view || f.alternate == view);
}

static void destroy_surface12(Gpu *g, Surface12 *s) {
    if (g->depth_pairs && s->target.view)
        discard_depth_pairs(g, s->target.view, s->alternate);
    for (uint32_t i = 0; i < 2; ++i)
        if (s->srv[i])
            free_id12(g->material, s->srv[i] - 1);
    vkDestroyFramebuffer(g->device, s->target.fb, NULL);
    vkDestroyImageView(g->device, s->target.view, NULL);
    vkDestroyImageView(g->device, s->alternate, NULL);
    vkDestroyImage(g->device, s->target.image, NULL);
    vkFreeMemory(g->device, s->target.texture, NULL);
    free(s);
}

static void collect_surfaces12(Gpu *g, int all) {
    while (g->retired_surfaces12) {
        Surface12 *s = g->retired_surfaces12;
        g->retired_surfaces12 = s->next;
        destroy_surface12(g, s);
    }
    while (all && g->surfaces12) {
        Surface12 *s = g->surfaces12;
        g->surfaces12 = s->next;
        destroy_surface12(g, s);
    }
}

void black_surface_release12(Gpu *g, Surface12 *s) {
    if (selected_color12(g, s) || g->draw_depth12 == s)
        select_surface(g, NULL, NULL);
    *s->prev = s->next;
    if (s->next)
        s->next->prev = s->prev;
    if ((g->pending || g->recording) && s->batch == g->batch) {
        s->next = g->retired_surfaces12;
        g->retired_surfaces12 = s;
    } else {
        destroy_surface12(g, s);
    }
}

static int allocate_layers12(Gpu *g, VkImageType type, VkExtent3D extent, uint32_t levels, uint32_t layers,
                             uint32_t format, VkFormat vk, VkImageUsageFlags usage,
                             VkSampleCountFlagBits samples, VkDeviceSize max_size, Surface12 **out) {
    Surface12 *s = calloc(1, sizeof(*s) + (layers > 1 ? layers * levels : 0));
    if (!s)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    s->extent = extent;
    s->type = type;
    s->samples = samples;
    s->target.levels = levels;
    s->layers = layers;
    s->missing_mips = layers == 1 && levels > 1 ? (1u << levels) - 1 : 0;
    s->format = vk;
    s->format12 = format;
    s->usage = usage;
    VkImageCreateFlags flags = samples == VK_SAMPLE_COUNT_1_BIT && surface_formats12[format].alternate
        ? VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0;
    VkImageCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                              .flags = flags,
                              .imageType = type,
                              .format = s->format,
                              .extent = s->extent,
                              .mipLevels = levels,
                              .arrayLayers = layers,
                              .samples = samples,
                              .tiling = VK_IMAGE_TILING_OPTIMAL,
                              .usage = usage};
    int rc = vkCreateImage(g->device, &info, NULL, &s->target.image);
    if (rc == VK_SUCCESS) {
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(g->device, s->target.image, &req);
        if (req.size > max_size)
            rc = VK_ERROR_FEATURE_NOT_PRESENT;
        else
            rc = allocate(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &s->target.texture);
    }
    if (rc == VK_SUCCESS)
        rc = vkBindImageMemory(g->device, s->target.image, s->target.texture, 0);
    if (rc == VK_SUCCESS && (usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)) {
        VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                      .image = s->target.image,
                                      .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                      .format = s->format,
                                      .subresourceRange = dsv_range12(s)};
        rc = vkCreateImageView(g->device, &view, NULL, &s->target.view);
    }
    if (rc != VK_SUCCESS) {
        destroy_surface12(g, s);
        return rc;
    }
    s->prev = &g->surfaces12;
    s->next = g->surfaces12;
    if (s->next)
        s->next->prev = &s->next;
    g->surfaces12 = *out = s;
    return VK_SUCCESS;
}

static int allocate_surface12(Gpu *g, VkImageType type, VkExtent3D extent, uint32_t levels, uint32_t format,
                              VkFormat vk, VkImageUsageFlags usage, VkSampleCountFlagBits samples,
                              Surface12 **out) {
    return allocate_layers12(g, type, extent, levels, 1, format, vk, usage, samples, UINT64_MAX, out);
}

int black_msaa_create12(Gpu *g, uint32_t width, uint32_t height, uint32_t format, uint32_t flags,
                        uint32_t samples, Surface12 **out) {
    if (!g || !g->device || !out || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    unsigned i;
    switch (format) {
    case 9: case 10: i = MSAA_RGBA16; break;
    case 27: case 28: i = MSAA_RGBA; break;
    case 87: case 90: i = MSAA_BGRA; break;
    case 39: case 40: i = MSAA_DEPTH; break;
    default: return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (samples != 4 || (i == MSAA_DEPTH ? flags != 2 && flags != 10 : flags != 1) ||
        !(g->adapter->d3d12 & msaa_formats12[i].bit))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const VkImageFormatProperties *limits = &g->adapter->msaa_limits12[i];
    uint32_t bytes = i == MSAA_DEPTH ? 4 : sample_formats[surface_formats12[format].primary].block.bytes;
    if (width > g->adapter->limits.maxFramebufferWidth || height > g->adapter->limits.maxFramebufferHeight ||
        width > limits->maxExtent.width || height > limits->maxExtent.height ||
        (uint64_t)width * height * bytes * samples > limits->maxResourceSize)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    return allocate_surface12(g, VK_IMAGE_TYPE_2D, (VkExtent3D){width, height, 1}, 1, format,
                              msaa_formats12[i].format, msaa_formats12[i].usage, VK_SAMPLE_COUNT_4_BIT, out);
}

int black_surface_resolve12(Gpu *g, Surface12 *dst, Surface12 *src, uint32_t format) {
    if (!g || !src || src->samples != VK_SAMPLE_COUNT_4_BIT ||
        (format != 28 && format != 87 && !(format == 10 && dst)) ||
        src->format != sample_formats[format].vk || !(src->usage & VK_IMAGE_USAGE_TRANSFER_SRC_BIT))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (dst && (dst->samples != VK_SAMPLE_COUNT_1_BIT || dst->type != VK_IMAGE_TYPE_2D ||
                dst->target.levels != 1 || !(dst->usage & VK_IMAGE_USAGE_TRANSFER_DST_BIT) ||
                dst->format != src->format))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkExtent3D size = dst ? dst->extent : g->extent;
    Target *target = dst ? &dst->target : g->current;
    if (!target->image || size.width != src->extent.width || size.height != src->extent.height)
        return VK_ERROR_INITIALIZATION_FAILED;
    // Android presents RGBA8 even when the guest requested a BGRA8 swap chain.
    int blit = !dst && g->target_format != src->format;
    if (blit) {
        if (format != 87 || g->target_format != VK_FORMAT_R8G8B8A8_UNORM || !g->adapter->blit_bgra12)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (!g->resolve_bgra12)
            CHECK(allocate_surface12(g, VK_IMAGE_TYPE_2D, size, 1, format, src->format,
                                     msaa_formats12[MSAA_BGRA].usage, VK_SAMPLE_COUNT_1_BIT,
                                     &g->resolve_bgra12));
        target = &g->resolve_bgra12->target;
    }
    if (src->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
        CHECK(initialize_mips12(g, src, 1, 0));
    CHECK(prepare_image_access(g, &src->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
    CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    VkImageResolve region = {.srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
                             .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
                             .extent = size};
    vkCmdResolveImage(g->cmd, src->target.image, src->target.layout, target->image, target->layout,
                      1, &region);
    src->batch = g->batch;
    if (dst)
        dst->batch = g->batch;
    if (blit) {
        CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
        CHECK(prepare(g, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
        VkOffset3D end = {(int32_t)size.width, (int32_t)size.height, 1};
        VkImageBlit copy = {.srcSubresource = region.srcSubresource, .srcOffsets[1] = end,
                            .dstSubresource = region.dstSubresource, .dstOffsets[1] = end};
        vkCmdBlitImage(g->cmd, target->image, target->layout, g->current->image, g->current->layout,
                       1, &copy, VK_FILTER_NEAREST);
    }
    return VK_SUCCESS;
}

enum { MAX_MIPS12 = 13 };

static int float_mips12(uint32_t format) {
    return format == 16 || format == 26 || format == 34 || format == 41 || format == 54;
}

static int color_surface12(Gpu *g, uint32_t width, uint32_t height, uint32_t levels,
                           uint32_t format, uint32_t flags, Surface12 **out) {
    SampleFormat pixel = sample_formats[surface_formats12[format].primary];
    unsigned family = extra_color12(pixel.vk);
    if (family == EXTRA_COLORS12)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const ColorCaps12 *caps = &extra_colors12[family];
    uint64_t need = caps->sample | (flags & 1 ? caps->target : 0) | (flags & 4 ? caps->storage : 0);
    if ((flags & ~5u) || (levels > 1 && flags && !(flags == 4 && float_mips12(format))) ||
        (color_features12(g->adapter, family) & need) != need)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                              VK_IMAGE_USAGE_SAMPLED_BIT;
    if (flags & 1) {
        if (width > g->adapter->limits.maxFramebufferWidth || height > g->adapter->limits.maxFramebufferHeight)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        usage |= VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    }
    if (flags & 4)
        usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    // Image limits depend on the exact combination of attachment and storage usage.
    VkImageFormatProperties *limits = &g->color_limits12[family][(flags & 1) | (flags >> 1)];
    VkFormat vk = caps->vk;
    if (!limits->maxMipLevels &&
        vkGetPhysicalDeviceImageFormatProperties(g->physical, vk, VK_IMAGE_TYPE_2D,
            VK_IMAGE_TILING_OPTIMAL, usage, 0, limits) != VK_SUCCESS)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    size_t bytes = 0;
    for (uint32_t mip = 0; mip < levels; ++mip)
        bytes += mip_size(width, mip) * mip_size(height, mip) * pixel.block.bytes;
    if (width > limits->maxExtent.width || height > limits->maxExtent.height ||
        levels > limits->maxMipLevels || bytes > limits->maxResourceSize ||
        !(limits->sampleCounts & VK_SAMPLE_COUNT_1_BIT))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (!out)
        return VK_SUCCESS;
    return allocate_surface12(g, VK_IMAGE_TYPE_2D, (VkExtent3D){width, height, 1}, levels, format,
                              vk, usage, VK_SAMPLE_COUNT_1_BIT, out);
}

uint32_t black_float_mips_supported12(Gpu *g, uint32_t w, uint32_t h, uint32_t levels,
                                       uint32_t format, uint32_t flags) {
    return g && g->device && w && h && w <= 4096 && h <= 4096 && levels > 1 && levels <= MAX_MIPS12 &&
           ((w | h) >> (levels - 1)) && float_mips12(format) && (flags == 0 || flags == 4) &&
           color_surface12(g, w, h, levels, format, flags, NULL) == VK_SUCCESS;
}

int black_surface_create12(Gpu *g, uint32_t width, uint32_t height, uint32_t format, uint32_t flags,
                           Surface12 **out) {
    if (!g || !g->device || !out || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (format == 2 || format == 16 || format == 41) {
        if (format == 2 && flags > 1 && flags != 5)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        return color_surface12(g, width, height, 1, format, flags, out);
    }
    if (format <= 4 || format >= sizeof(surface_formats12) / sizeof(*surface_formats12))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (format == 62) {
        if (flags != 4 || !(g->adapter->d3d12 & R8_UINT_STORAGE12))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        const VkImageFormatProperties *limits = &g->adapter->r8_uint_limits12;
        if (width > limits->maxExtent.width || height > limits->maxExtent.height ||
            (uint64_t)width * height > limits->maxResourceSize)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        return allocate_surface12(g, VK_IMAGE_TYPE_2D, (VkExtent3D){width, height, 1}, 1, format,
                                  VK_FORMAT_R8_UINT, r8_uint_usage12, VK_SAMPLE_COUNT_1_BIT, out);
    }
    SurfaceFormat12 f = surface_formats12[format];
    if (format == 11 || format == 24 || format == 26 || format == 56 || f.primary == 54 ||
        ((flags & 5) && (format == 34 || format == 35 || f.primary == 49 || f.primary == 61)))
        return color_surface12(g, width, height, 1, format, flags, out);
    int stencil = format == 19 || format == 20;
    int depth = stencil || format == 39 || format == 40;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (f.sample_bit && ((flags & ~8u) || !(black_gpu_sample_formats12(g) & f.sample_bit)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (format == 10 && flags == 5) {
        const uint64_t need = RGBA16_TARGET12 | RGBA16_SAMPLE12 | ARRAY_STORAGE12(0);
        VkImageFormatProperties limits;
        usage = array_storage_usage12 | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
        if ((g->adapter->d3d12 & need) != need ||
            vkGetPhysicalDeviceImageFormatProperties(g->physical, VK_FORMAT_R16G16B16A16_SFLOAT,
                VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, usage, 0, &limits) != VK_SUCCESS)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (width > g->adapter->limits.maxFramebufferWidth || height > g->adapter->limits.maxFramebufferHeight ||
            width > limits.maxExtent.width || height > limits.maxExtent.height ||
            (uint64_t)width * height * 8 > limits.maxResourceSize || !(limits.sampleCounts & VK_SAMPLE_COUNT_1_BIT))
            return VK_ERROR_FEATURE_NOT_PRESENT;
    } else if (f.primary == 10) {
        uint32_t need = (flags & 1 ? RGBA16_TARGET12 : 0) | (flags & 8 ? 0 : RGBA16_SAMPLE12);
        if ((flags & ~9u) || (g->adapter->d3d12 & need) != need)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (depth) {
        uint32_t supported = stencil ? (g->adapter->d3d12 & D32S8_TARGET12) : black_gpu_depth_supported12(g);
        if ((flags != 2 && flags != 10) || !supported)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
        if (width > limits->maxImageDimension2D || height > limits->maxImageDimension2D ||
            width > limits->maxFramebufferWidth || height > limits->maxFramebufferHeight ||
            (stencil && (width > g->adapter->d32s8_extent12.width ||
                         height > g->adapter->d32s8_extent12.height)))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        usage |= VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
        if (format == 40)
            usage |= VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
        if (format == 39 && !(flags & 8) && (g->adapter->d3d12 & 1024))
            usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    } else {
        if (!f.primary || (flags & 2))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        usage |= VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
        if (flags & 1)
            usage |= VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
        if (flags & 4)
            usage |= VK_IMAGE_USAGE_STORAGE_BIT;
        if (!(flags & 8))
            usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    }
    VkFormat vk = stencil ? VK_FORMAT_D32_SFLOAT_S8_UINT :
                  depth ? VK_FORMAT_D32_SFLOAT : sample_formats[f.primary].vk;
    return allocate_surface12(g, VK_IMAGE_TYPE_2D, (VkExtent3D){width, height, 1}, 1, format,
                              vk, usage, VK_SAMPLE_COUNT_1_BIT, out);
}

int black_array_create12(Gpu *g, uint32_t width, uint32_t height, uint32_t levels, uint32_t layers,
                         uint32_t format, uint32_t flags, Surface12 **out) {
    if (!out)
        return VK_ERROR_INITIALIZATION_FAILED;
    *out = NULL;
    if (!g || !g->device || !width || !height || width > 4096 || height > 4096 ||
        !levels || levels > MAX_MIPS12 || !((width | height) >> (levels - 1)) ||
        !layers || layers > 2048 || (layers == 1 && flags != 4))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkImageUsageFlags usage;
    const VkImageFormatProperties *limits;
    if (flags == 4 && (format == 10 || (format >= 2 && format <= 4))) {
        unsigned i = format == 10 ? 0 : format - 1;
        if (!(g->adapter->d3d12 & ARRAY_STORAGE12(i)))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        usage = array_storage_usage12;
        limits = &g->adapter->array_storage_limits12[i];
    } else if (!flags && ((format >= 70 && format <= 84) || (format >= 94 && format <= 99))) {
        if (!(black_gpu_sample_formats12(g) & surface_formats12[format].sample_bit) ||
            !sample_image12(g, format))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
        limits = &g->mip_limits12[format];
    } else {
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (width > limits->maxExtent.width || height > limits->maxExtent.height ||
        levels > limits->maxMipLevels || layers > limits->maxArrayLayers ||
        layers > g->adapter->limits.maxImageArrayLayers || !(limits->sampleCounts & VK_SAMPLE_COUNT_1_BIT))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    SampleFormat pixel = sample_formats[surface_formats12[format].primary];
    TexelBlock block = pixel.block;
    uint64_t size = 0;
    for (uint32_t i = 0; i < levels; ++i)
        size += blocks(mip_size(width, i), block.dim) * blocks(mip_size(height, i), block.dim) * block.bytes;
    if (size * layers > limits->maxResourceSize)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    return allocate_layers12(g, VK_IMAGE_TYPE_2D, (VkExtent3D){width, height, 1}, levels, layers,
                             format, pixel.vk, usage, VK_SAMPLE_COUNT_1_BIT, limits->maxResourceSize, out);
}

int black_mip_create12(Gpu *g, uint32_t width, uint32_t height, uint32_t levels, uint32_t format,
                       uint32_t flags, Surface12 **out) {
    if (!g || !g->device || !out || !width || !height || width > 4096 || height > 4096 ||
        !levels || levels > MAX_MIPS12 || !((width | height) >> (levels - 1)))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (levels > 1 && float_mips12(format) && (flags == 4 || format == 16 || format == 41))
        return color_surface12(g, width, height, levels, format, flags, out);
    if ((flags & ~8u) || format <= 4 || format >= sizeof(surface_formats12) / sizeof(*surface_formats12))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    SurfaceFormat12 f = surface_formats12[format];
    if (format == 11 || format == 24 || format == 26 || format == 56 || f.primary == 54)
        return color_surface12(g, width, height, levels, format, flags, out);
    if (!f.primary || f.primary == 16 || f.primary == 41 ||
        (f.sample_bit && !(black_gpu_sample_formats12(g) & f.sample_bit)) ||
        (f.primary == 10 && !(g->adapter->d3d12 & RGBA16_SAMPLE12)) || !sample_image12(g, format))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    VkFormat vk = sample_formats[f.primary].vk;
    const VkImageFormatProperties *limits = &g->mip_limits12[format];
    if (width > limits->maxExtent.width || height > limits->maxExtent.height ||
        levels > limits->maxMipLevels || !(limits->sampleCounts & VK_SAMPLE_COUNT_1_BIT))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    return allocate_surface12(g, VK_IMAGE_TYPE_2D, (VkExtent3D){width, height, 1}, levels,
                              format, vk, flags & 8 ? usage : usage | VK_IMAGE_USAGE_SAMPLED_BIT,
                              VK_SAMPLE_COUNT_1_BIT, out);
}

static int volume_support12(Gpu *g, SurfaceFormat12 f, int storage, VkImageFormatProperties *limits) {
    VkImageUsageFlags usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                              VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (storage) {
        VkFormatProperties props;
        vkGetPhysicalDeviceFormatProperties(g->physical, sample_formats[f.primary].vk, &props);
        if (!(props.optimalTilingFeatures & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT))
            return 0;
        usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    }
    // Only multi-view families require a mutable linear base and an alternate view.
    uint32_t views[] = {f.primary, f.alternate, f.primary};
    for (unsigned i = 0; i < (f.alternate ? 3u : 1u); ++i) {
        VkImageFormatProperties props;
        VkImageCreateFlags flags = i == 2 ? VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0;
        if (!black_gpu_sample_layout(g, views[i]).bytes ||
            vkGetPhysicalDeviceImageFormatProperties(g->physical, sample_formats[views[i]].vk,
                VK_IMAGE_TYPE_3D, VK_IMAGE_TILING_OPTIMAL, usage, flags, &props) != VK_SUCCESS ||
            !(props.sampleCounts & VK_SAMPLE_COUNT_1_BIT))
            return 0;
        if (!i)
            *limits = props;
        if (props.maxExtent.width < limits->maxExtent.width)
            limits->maxExtent.width = props.maxExtent.width;
        if (props.maxExtent.height < limits->maxExtent.height)
            limits->maxExtent.height = props.maxExtent.height;
        if (props.maxExtent.depth < limits->maxExtent.depth)
            limits->maxExtent.depth = props.maxExtent.depth;
        if (props.maxResourceSize < limits->maxResourceSize)
            limits->maxResourceSize = props.maxResourceSize;
    }
    return 1;
}

uint32_t black_gpu_volume_formats12(Gpu *g) {
    if (!g)
        return 0;
    if (!g->volumes_checked12) {
        // Storage usage can impose tighter limits than sampling alone.
        static const struct { uint8_t base, storage; } families[] = {
            {27, 0}, {90, 0}, {60, 0}, {60, 1}, {26, 0}, {26, 1},
            {34, 0}, {34, 1}, {54, 0}, {54, 1}, {10, 0}, {10, 1},
            {41, 0}, {41, 1}, {16, 0}, {16, 1}, {2, 0}, {2, 1}};
        _Static_assert(sizeof(families) / sizeof(*families) ==
                       sizeof(g->volume_limits12) / sizeof(*g->volume_limits12),
                       "D3D12 volume family limits");
        for (unsigned i = 0; i < sizeof(families) / sizeof(*families); ++i) {
            SurfaceFormat12 format = surface_formats12[families[i].base];
            if (volume_support12(g, format, families[i].storage, &g->volume_limits12[i]))
                g->volume_formats12 |= 1u << i;
        }
        g->volumes_checked12 = 1;
    }
    return g->volume_formats12;
}

int black_volume_check12(Gpu *g, uint32_t width, uint32_t height, uint32_t depth,
                         uint32_t format, uint32_t flags) {
    if (!g || !g->device || !width || !height || !depth ||
        width > 2048 || height > 2048 || depth > 2048 ||
        (uint64_t)width * height * depth > 4096u * 4096u)
        return VK_ERROR_INITIALIZATION_FAILED;
    unsigned family;
    switch (format) {
    case 27: case 28: case 29: family = 0; break;
    case 87: case 90: case 91: family = 1; break;
    case 60: case 61: family = 2; break;
    case 26: family = 4; break;
    case 34: family = 6; break;
    case 54: family = 8; break;
    case 10: family = 10; break;
    case 41: family = 12; break;
    case 16: family = 14; break;
    case 2: family = 16; break;
    default: return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (flags == 4 && family >= 2)
        ++family;
    else if (flags & ~8u)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (!(black_gpu_volume_formats12(g) & (1u << family)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const VkImageFormatProperties *limits = &g->volume_limits12[family];
    uint32_t primary = surface_formats12[format].primary;
    uint64_t bytes = (uint64_t)width * height * depth * sample_formats[primary].block.bytes;
    if (width > limits->maxExtent.width || height > limits->maxExtent.height ||
        depth > limits->maxExtent.depth || bytes > limits->maxResourceSize)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    return VK_SUCCESS;
}

int black_volume_create12(Gpu *g, uint32_t width, uint32_t height, uint32_t depth, uint32_t format,
                          uint32_t flags, Surface12 **out) {
    if (!out)
        return VK_ERROR_INITIALIZATION_FAILED;
    *out = NULL;
    CHECK(black_volume_check12(g, width, height, depth, format, flags));
    uint32_t primary = surface_formats12[format].primary;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    if (flags == 4)
        usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    if (!(flags & 8))
        usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    VkFormat vk = sample_formats[primary].vk;
    return allocate_surface12(g, VK_IMAGE_TYPE_3D, (VkExtent3D){width, height, depth}, 1, format,
                              vk, usage, VK_SAMPLE_COUNT_1_BIT, out);
}

int black_surface_view12(Gpu *g, Surface12 *s, uint32_t format) {
    if (!g || !s)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (s->format == VK_FORMAT_D32_SFLOAT_S8_UINT)
        return format == 20 ? VK_SUCCESS : VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (s->format == VK_FORMAT_D32_SFLOAT) {
        // DSV D32_FLOAT and SRV R32_FLOAT share one depth-aspect view.
        if (format == 40 || (format == 41 && (s->usage & VK_IMAGE_USAGE_SAMPLED_BIT)))
            return VK_SUCCESS;
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (!compatible_view12(s->format12, format) ||
        (s->samples != VK_SAMPLE_COUNT_1_BIT && format != surface_formats12[s->format12].primary) ||
        !(s->usage & (VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                       VK_IMAGE_USAGE_STORAGE_BIT)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkFormat vk = sample_formats[format].vk;
    VkImageView *slot = vk == s->format ? &s->target.view : &s->alternate;
    if (*slot)
        return VK_SUCCESS;
    VkImageViewType view_type = s->layers > 1 ? VK_IMAGE_VIEW_TYPE_2D_ARRAY :
                                s->type == VK_IMAGE_TYPE_3D ? VK_IMAGE_VIEW_TYPE_3D : VK_IMAGE_VIEW_TYPE_2D;
    VkImageViewCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = s->target.image,
                                  .viewType = view_type,
                                  .format = vk,
                                  .subresourceRange = rgba};
    info.subresourceRange.levelCount = s->target.levels;
    info.subresourceRange.layerCount = s->layers;
    return vkCreateImageView(g->device, &info, NULL, slot);
}

static float srgb12(float x) {
    return x <= 0.0031308f ? 12.92f * x : 1.055f * powf(x, 1.0f / 2.4f) - 0.055f;
}

int black_surface_clear_depth_stencil12(Gpu *g, Surface12 *s, uint32_t flags, float depth,
                                        uint32_t stencil) {
    if (!g || !s || !(s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) ||
        !flags || flags > 3 || ((flags & 1) && !(depth >= 0.0f && depth <= 1.0f)) ||
        ((flags & 2) && (s->format != VK_FORMAT_D32_SFLOAT_S8_UINT || stencil > 255)))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkClearDepthStencilValue value = {flags & 1 ? depth : 0.0f, flags & 2 ? stencil : 0};
    VkImageSubresourceRange both = dsv_range12(s), clear_range = both;
    // Both aspects share a layout. Preserve the untouched aspect after first use.
    if (s->target.layout != VK_IMAGE_LAYOUT_UNDEFINED)
        clear_range.aspectMask = (flags & 1 ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                                 (flags & 2 ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
    if (g->rendering && g->draw_depth12 == s && !g->depth_read12) {
        VkClearAttachment clear = {.aspectMask = clear_range.aspectMask,
                                   .clearValue.depthStencil = value};
        VkClearRect rect = {.rect.extent = {s->extent.width, s->extent.height}, .layerCount = 1};
        vkCmdClearAttachments(g->cmd, 1, &clear, 1, &rect);
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    end_draw(g);
    transition_depth(g, s->target.image, &s->target.layout, both,
                     VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    vkCmdClearDepthStencilImage(g->cmd, s->target.image, s->target.layout, &value, 1, &clear_range);
    s->batch = g->batch;
    return VK_SUCCESS;
}

int black_surface_clear_depth12(Gpu *g, Surface12 *s, float depth) {
    return black_surface_clear_depth_stencil12(g, s, 1, depth, 0);
}

int black_surface_clear12(Gpu *g, Surface12 *s, uint32_t format, const float *color) {
    if (!s || !(s->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) ||
        (s->samples != VK_SAMPLE_COUNT_1_BIT && format != surface_formats12[s->format12].primary) ||
        !compatible_view12(s->format12, format))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkClearColorValue value;
    memcpy(value.float32, color, sizeof(value.float32));
    if ((format == 29 || format == 91) && sample_formats[format].vk != s->format) {
        for (unsigned i = 0; i < 3; i++)
            value.float32[i] = srgb12(value.float32[i]);
    }
    CHECK(clear_target(g, s, value.float32));
    s->batch = g->batch;
    return VK_SUCCESS;
}

int black_surface_mip12(Gpu *g, Surface12 *s, Heap12 *h, uint64_t offset, uint32_t pitch,
                        const void *upload, uint32_t subresource) {
    if (!g || !s || subresource >= s->target.levels * s->layers)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (s->samples != VK_SAMPLE_COUNT_1_BIT ||
        ((s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) && s->format12 != 40))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    TexelBlock block = s->format12 == 40 ? (TexelBlock){4, 1} :
                       sample_formats[surface_formats12[s->format12].primary].block;
    CHECK(heap_texture12(g, s, subresource, block, h, offset, pitch, upload));
    s->batch = g->batch;
    return VK_SUCCESS;
}

int black_surface_texture12(Gpu *g, Surface12 *s, Heap12 *h, uint64_t offset, uint32_t pitch,
                            const void *upload) {
    return s ? black_surface_mip12(g, s, h, offset, pitch, upload, 0)
             : black_heap_texture12(g, h, offset, pitch, upload);
}

int black_surface_copy12(Gpu *g, Surface12 *dst, uint32_t to, Surface12 *src, uint32_t from) {
    if (!g || !src || !dst || src == dst || from >= src->target.levels * src->layers ||
        to >= dst->target.levels * dst->layers || !src->target.image || !dst->target.image)
        return VK_ERROR_INITIALIZATION_FAILED;
    const int depth = src->format12 == 40 && dst->format12 == 40;
    if (src->samples != VK_SAMPLE_COUNT_1_BIT || dst->samples != VK_SAMPLE_COUNT_1_BIT ||
        src->type != dst->type || !(src->usage & VK_IMAGE_USAGE_TRANSFER_SRC_BIT) ||
        !(dst->usage & VK_IMAGE_USAGE_TRANSFER_DST_BIT) ||
        (!depth && ((src->usage | dst->usage) & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    TexelBlock a = depth ? (TexelBlock){4, 1} : sample_formats[surface_formats12[src->format12].primary].block;
    TexelBlock b = depth ? a : sample_formats[surface_formats12[dst->format12].primary].block;
    uint32_t sl = from / src->target.levels, sm = from % src->target.levels;
    uint32_t dl = to / dst->target.levels, dm = to % dst->target.levels;
    VkExtent3D size = {mip_size(src->extent.width, sm), mip_size(src->extent.height, sm),
                       mip_size(src->extent.depth, sm)};
    if (a.bytes != b.bytes || a.dim != b.dim || size.width != mip_size(dst->extent.width, dm) ||
        size.height != mip_size(dst->extent.height, dm) || size.depth != mip_size(dst->extent.depth, dm))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkImageLayout layout = src->layers > 1 ? (VkImageLayout)src->layouts[from] : src->target.layout;
    if (layout == VK_IMAGE_LAYOUT_UNDEFINED || (src->missing_mips & (1u << sm)))
        CHECK(initialize_mips12(g, src, 1u << sm, sl));
    uint32_t missing = dst->missing_mips & (1u << dm);
    CHECK(prepare_transfer12(g, src, sl, sm, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
    CHECK(prepare_transfer12(g, dst, dl, dm, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, missing != 0));
    VkImageAspectFlags aspect = depth ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT;
    VkImageCopy region = {.srcSubresource = {aspect, sm, sl, 1},
                          .dstSubresource = {aspect, dm, dl, 1},
                          .extent = size};
    vkCmdCopyImage(g->cmd, src->target.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                   dst->target.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);
    dst->missing_mips &= ~missing;
    src->batch = dst->batch = g->batch;
    return VK_SUCCESS;
}
