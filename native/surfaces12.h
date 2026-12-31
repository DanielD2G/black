#pragma once
#include <math.h>

static int large_buffers12(const Gpu *g);
static uint32_t resident_pool_need12(const Gpu *g);

uint32_t black_gpu_shader_caps12(Gpu *g) {
    if (!g || !g->device || !g->catalog->api11)
        return 0;
    const VkPhysicalDeviceDescriptorIndexingFeatures *f = &g->indexing12;
    uint32_t caps = f->runtimeDescriptorArray && f->descriptorBindingPartiallyBound &&
                    f->shaderSampledImageArrayNonUniformIndexing &&
                    f->shaderStorageBufferArrayNonUniformIndexing &&
                    f->shaderStorageImageArrayNonUniformIndexing;
    if (g->int64_enabled)
        caps |= 2;
    caps |= g->shader_integer_caps12;
    if (g->demote)
        caps |= 128;
    VkPhysicalDeviceProperties basic;
    vkGetPhysicalDeviceProperties(g->physical, &basic);
    if (g->adapter->limits.minStorageBufferOffsetAlignment <= 16)
        caps |= 1u << 16;
    // Tier 2's 64 UAVs occupy slots in the same million-entry heap as
    // SRVs and CBVs. Only samplers have a separate heap.
    const VkPhysicalDeviceDescriptorIndexingProperties *limits = &g->indexed_limits12;
    if (limits->maxPerStageDescriptorUpdateAfterBindSampledImages >= 1000000 &&
        limits->maxDescriptorSetUpdateAfterBindSampledImages >= 1000000 &&
        limits->maxPerStageDescriptorUpdateAfterBindSamplers >= 2048 &&
        limits->maxDescriptorSetUpdateAfterBindSamplers >= 2048 &&
        large_buffers12(g) &&
        limits->maxPerStageDescriptorUpdateAfterBindStorageImages >= 64 &&
        limits->maxPerStageUpdateAfterBindResources >= 1000000 &&
        limits->maxUpdateAfterBindDescriptorsInAllPools >= 1002048 &&
        limits->maxUpdateAfterBindDescriptorsInAllPools >= resident_pool_need12(g))
        caps |= 1u << 17;
    if (basic.apiVersion < VK_API_VERSION_1_1)
        return caps;
    VkPhysicalDeviceFeatures features;
    vkGetPhysicalDeviceFeatures(g->physical, &features);
    if (features.shaderInt16)
        caps |= 4;
    VkPhysicalDeviceSubgroupProperties subgroup = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES};
    VkPhysicalDeviceProperties2 properties = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                                              .pNext = &subgroup};
    vkGetPhysicalDeviceProperties2(g->physical, &properties);
    if (g->flush32)
        caps |= 8;
    if (g->preserve32)
        caps |= 1u << 18;
    caps |= g->half12 << 19;
    caps |= g->logic12 << 21;
    caps |= (uint32_t)g->dots12 << 22;
    black_profile_subgroups(&subgroup);
    const VkShaderStageFlags stages = VK_SHADER_STAGE_COMPUTE_BIT | VK_SHADER_STAGE_FRAGMENT_BIT;
    const VkSubgroupFeatureFlags operations = VK_SUBGROUP_FEATURE_BASIC_BIT |
        VK_SUBGROUP_FEATURE_VOTE_BIT | VK_SUBGROUP_FEATURE_ARITHMETIC_BIT |
        VK_SUBGROUP_FEATURE_BALLOT_BIT | VK_SUBGROUP_FEATURE_SHUFFLE_BIT | VK_SUBGROUP_FEATURE_QUAD_BIT;
    if ((subgroup.supportedStages & stages) == stages &&
        (subgroup.supportedOperations & operations) == operations && subgroup.subgroupSize <= 128)
        caps |= subgroup.subgroupSize << 8;
    return caps;
}

uint64_t black_gpu_extended_colors12(Gpu *g) { return g ? g->adapter->extended_colors12 : 0; }

// What Vulkan does with images of a DXGI format, then with buffers. Both are zero
// without a counterpart.
void black_gpu_format_features12(Gpu *g, uint32_t format, uint32_t out[3]) {
    out[0] = out[1] = out[2] = 0;
    VkFormat vk = dxgi_format12(format);
    if (!g || !vk || (format == 115 && !g->packed4444))
        return;
    if (g->adapter->decode_bc[format])
        vk = decoded_format12(format);
    else if (vk == VK_FORMAT_D24_UNORM_S8_UINT)
        vk = g->adapter->d24_format12;
    if (!vk)
        return;
    VkFormatProperties props;
    black_format_properties(g->physical, vk, &props);
    out[0] = props.optimalTilingFeatures;
    out[1] = props.bufferFeatures;
    const int depth = !!(out[0] & VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT);
    if (!g->adapter->decode_bc[format] && (depth || (out[0] & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT))) {
        const VkPhysicalDeviceLimits *l = &g->adapter->limits;
        VkImageUsageFlags usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
            VK_IMAGE_USAGE_TRANSFER_DST_BIT | (depth ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT :
                                               VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT);
        VkImageFormatProperties image;
        if (black_image_properties(g->physical, vk, VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, usage, 0, &image) == VK_SUCCESS) {
            out[2] = image.sampleCounts & (depth ? l->framebufferDepthSampleCounts : l->framebufferColorSampleCounts);
            if (black_pair_samples12(g) && (out[2] & 4))
                out[2] |= 8;
        }
    }
    if (!vertex_format(format).vk)
        out[1] &= ~VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT;
}

uint32_t black_gpu_depth_supported12(Gpu *g) { return g && g->adapter->depth12; }

uint32_t black_gpu_bgra_vertex12(Gpu *g) { return g ? g->adapter->bgra_vertex12 : 0; }

static int sample_image12(Gpu *g, uint32_t format) {
    VkImageFormatProperties *limits = &g->mip_limits12[format];
    if (limits->maxMipLevels)
        return 1;
    SurfaceFormat12 f = surface_formats12[format];
    VkImageCreateFlags flags = f.alternate ? VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0;
    const VkImageUsageFlags usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                                    VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (g->adapter->decode_bc[format])
        return black_image_properties(g->physical, decoded_format12(format),
            VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, usage, flags, limits) == VK_SUCCESS;
    return black_gpu_sample_layout(g, f.primary).bytes &&
           (!f.alternate || black_gpu_sample_layout(g, f.alternate).bytes) &&
           black_image_properties(g->physical, sample_formats[f.primary].vk,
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

// D3D12 lets a shader read a fully typed UNORM color as sRGB, and the other way around.
// Return that view format.
static uint32_t srgb_view12(uint32_t base) {
    switch (base) {
    case 28: return 29;
    case 29: return 28;
    case 87: return 91;
    case 91: return 87;
    case 71: case 74: case 77: case 98: return base + 1;
    case 72: case 75: case 78: case 99: return base - 1;
    default: return 0;
    }
}

// A shader can write whole words to a typeless color of 32 bits. Such an image
// lists more formats, which costs its compression on some devices, so render
// targets of a single level go without. Those with more have them for a shader
// that makes the levels.
static int words12(uint32_t base, VkImageUsageFlags usage, uint32_t levels) {
    return (base == 23 || base == 27 || base == 33 || base == 90 || base == 92) &&
           (usage & VK_IMAGE_USAGE_STORAGE_BIT) && (levels > 1 || !(usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT));
}

// The same rule covers both planes of a fully typed depth-stencil texture.
static int typed_view12(uint32_t base, uint32_t view) {
    return (base == 20 && (view == 21 || view == 22)) || (base == 45 && (view == 46 || view == 47)) ||
           (base == 40 && view == 41) || (base == 55 && view == 56) ||
           (view && view == srgb_view12(base));
}

static int compatible_view12(uint32_t base, uint32_t view) {
    if (!dxgi_format12(base) || !dxgi_format12(view))
        return 0;
    SurfaceFormat12 f = surface_formats12[base], v = surface_formats12[view];
    return v.primary == view &&
           (base == view || typed_view12(base, view) || (f.primary != base && f.family == v.family));
}

typedef struct View12 {
    struct View12 *next;
    VkImageView view;
    VkImage image;
    VkImageSubresourceRange range;
    VkImageViewType type;
    VkImageUsageFlags usage;
    uint32_t format, mapping, min_lod;
} View12;

// Attachment slices keep their own layout, clears and views over one image, so
// a shader can read the same storage as an array.
typedef struct Slices12 {
    uint32_t count, live, released;
    Surface12 *list[];
} Slices12;

// A game places thousands of small textures, and the number of device
// allocations is limited. Images of up to IMAGE_LIMIT12 share larger blocks.
// Render and storage images can outlive the batch of sampled textures
// created with them. Keep them from pinning holes in the larger blocks.
static VkDeviceSize image_block_size12(VkImageUsageFlags usage) {
    const VkImageUsageFlags writable = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
        VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_STORAGE_BIT;
    return (usage & writable ? 16u : 32u) << 20;
}

#define IMAGE_LIMIT12 ((VkDeviceSize)4 << 20)

typedef struct {
    VkDeviceSize at, size;
} FreeRange12;

typedef struct ImageBlock12 {
    struct ImageBlock12 *next;
    VkDeviceMemory memory;
    VkDeviceSize size;
    uint32_t type, heap, live;
    uint32_t count, capacity; // free ranges in address order, never adjacent
    FreeRange12 *ranges;
} ImageBlock12;

static int insert_range12(ImageBlock12 *b, uint32_t i, FreeRange12 range) {
    if (b->count == b->capacity) {
        uint32_t n = b->capacity ? b->capacity * 2 : 16;
        FreeRange12 *ranges = realloc(b->ranges, n * sizeof(*ranges));
        if (!ranges)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        b->ranges = ranges;
        b->capacity = n;
    }
    memmove(b->ranges + i + 1, b->ranges + i, (b->count++ - i) * sizeof(*b->ranges));
    b->ranges[i] = range;
    return VK_SUCCESS;
}

static void remove_range12(ImageBlock12 *b, uint32_t i) {
    memmove(b->ranges + i, b->ranges + i + 1, (--b->count - i) * sizeof(*b->ranges));
}

static int take_range12(ImageBlock12 *b, VkMemoryRequirements req, VkDeviceSize *offset) {
    for (uint32_t i = 0; i < b->count; ++i) {
        FreeRange12 r = b->ranges[i];
        VkDeviceSize at = (r.at + req.alignment - 1) & ~(req.alignment - 1), end = r.at + r.size;
        if (at > end || req.size > end - at)
            continue;
        FreeRange12 after = {at + req.size, end - at - req.size};
        if (at > r.at) {
            if (after.size)
                CHECK(insert_range12(b, i + 1, after));
            b->ranges[i].size = at - r.at;
        } else if (after.size) {
            b->ranges[i] = after;
        } else {
            remove_range12(b, i);
        }
        *offset = at;
        ++b->live;
        return VK_SUCCESS;
    }
    return VK_ERROR_OUT_OF_POOL_MEMORY;
}

static void free_block12(Gpu *g, ImageBlock12 *b) {
    ImageBlock12 **p = &g->image_blocks12;
    while (*p != b)
        p = &(*p)->next;
    *p = b->next;
    free_device_memory(g, b->memory);
    account_memory12(g->adapter, b->heap, -(int64_t)b->size);
    free(b->ranges);
    free(b);
}

static void give_range12(Gpu *g, ImageBlock12 *b, FreeRange12 r) {
    uint32_t i = 0;
    while (i < b->count && b->ranges[i].at < r.at)
        ++i;
    if (i < b->count && r.at + r.size == b->ranges[i].at) {
        r.size += b->ranges[i].size;
        remove_range12(b, i);
    }
    if (i && b->ranges[i - 1].at + b->ranges[i - 1].size == r.at)
        b->ranges[i - 1].size += r.size;
    else
        insert_range12(b, i, r); // On failure the range only stays unused.
    if (!--b->live)
        free_block12(g, b);
}

static int reuse_image_block12(Gpu *g, Surface12 *s, VkMemoryRequirements req, uint32_t type, VkDeviceSize size) {
    for (ImageBlock12 *b = g->image_blocks12; b; b = b->next) {
        if (b->type != type || (size && b->size != size))
            continue;
        int rc = take_range12(b, req, &s->block_offset);
        if (rc == VK_SUCCESS)
            s->block = b;
        if (rc != VK_ERROR_OUT_OF_POOL_MEMORY)
            return rc;
    }
    return VK_ERROR_OUT_OF_POOL_MEMORY;
}

static int place_image12(Gpu *g, VkMemoryRequirements req, Surface12 *s) {
    VkPhysicalDeviceMemoryProperties props;
    vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
    uint32_t type = 0;
    while (type < props.memoryTypeCount &&
           (!(req.memoryTypeBits & (1u << type)) ||
            !(props.memoryTypes[type].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)))
        ++type;
    if (type == props.memoryTypeCount)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    const VkDeviceSize size = image_block_size12(s->usage);
    int rc = reuse_image_block12(g, s, req, type, size);
    if (rc != VK_ERROR_OUT_OF_POOL_MEMORY)
        return rc;
    ImageBlock12 *b = calloc(1, sizeof(*b));
    if (!b)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    b->size = size;
    b->type = type;
    b->heap = props.memoryTypes[type].heapIndex;
    rc = insert_range12(b, 0, (FreeRange12){0, size});
    if (rc == VK_SUCCESS) {
        VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                     .allocationSize = size, .memoryTypeIndex = type};
        rc = allocate_device_memory(g, &info, &b->memory);
    }
    if (rc == VK_SUCCESS)
        rc = take_range12(b, req, &s->block_offset);
    if (rc != VK_SUCCESS) {
        free_device_memory(g, b->memory);
        free(b->ranges);
        free(b);
        // At the allocation limit, either class can hold the image.
        if (rc != VK_ERROR_DEVICE_LOST && reuse_image_block12(g, s, req, type, 0) == VK_SUCCESS)
            return VK_SUCCESS;
        return rc;
    }
    account_memory12(g->adapter, b->heap, size);
    b->next = g->image_blocks12;
    g->image_blocks12 = s->block = b;
    return VK_SUCCESS;
}

#include "image_heap12.h"

static void destroy_surface12(Gpu *g, Surface12 *s) {
    ++g->draw_epoch;
    if (g->depth_pairs && s->target.view)
        discard_depth_pairs(g, s->target.view, s->views.alternate);
    for (uint32_t i = 0; i < 2; ++i)
        if (s->views.srv[i])
            free_id12(g->material, s->views.srv[i] - 1);
    for (unsigned i = 0; i < 4; ++i)
        if (s->views.mapped_srv[i])
            free_id12(g->material, s->views.mapped_srv[i] - 1);
    vkDestroyFramebuffer(g->device, s->target.fb, NULL);
    free(s->views.index);
    while (s->views.list) {
        View12 *v = s->views.list;
        s->views.list = v->next;
        expire12(g, (uint64_t)v->view);
        if (v->view != s->target.view && v->view != s->views.alternate) {
            discard_depth_pairs(g, v->view, VK_NULL_HANDLE);
            vkDestroyImageView(g->device, v->view, NULL);
        }
        free(v);
    }
    expire12(g, (uint64_t)s->target.view);
    expire12(g, (uint64_t)s->views.alternate);
    vkDestroyImageView(g->device, s->target.view, NULL);
    vkDestroyImageView(g->device, s->views.alternate, NULL);
    vkDestroyImage(g->device, s->views.drawn, NULL);
    if (s->slices) {
        // The last slice releases the shared image.
        s->slices->list[s->target.slice] = NULL;
        if (--s->slices->live)
            s->target.image = VK_NULL_HANDLE, s->target.texture = VK_NULL_HANDLE, s->allocation_size = 0, s->block = NULL;
        else
            free(s->slices);
    }
    if (s->target.whole)
        s->target.image = VK_NULL_HANDLE;
    vkDestroyImage(g->device, s->target.image, NULL);
    leave_heap12(g, s);
    free_device_memory(g, s->target.texture);
    if (s->block)
        give_range12(g, s->block, (FreeRange12){s->block_offset, s->allocation_size});
    else if (s->allocation_size)
        account_memory12(g->adapter, s->allocation_heap, -(int64_t)s->allocation_size);
    free_sparse12(g, s->sparse);
    if (s->bc) {
        for (uint32_t n = 0; n < s->layers * s->target.levels; ++n)
            free(s->bc[n]);
        free(s->bc);
    }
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
    while (all && g->image_heaps12)
        free_image_heap12(g, g->image_heaps12);
}

void black_surface_extent12(const Surface12 *s, uint32_t *size) {
    size[0] = s->extent.width;
    size[1] = s->extent.height;
}

void black_target_extent12(const Gpu *g, uint32_t *size) {
    size[0] = g->extent.width;
    size[1] = g->extent.height;
}

// Whether the attachments of a draw differ in size. No color image stands for
// the one that the display shows.
int black_uneven_targets12(const Gpu *g, const Surface12 *color, const Surface12 *depth,
                           Surface12 *const extra[7]) {
    const VkExtent3D size = color ? color->extent : g->extent;
    for (unsigned i = 0; i < 8; ++i) {
        const Surface12 *s = i < 7 ? extra[i] : depth;
        if (s && (s->extent.width != size.width || s->extent.height != size.height))
            return 1;
    }
    return 0;
}

void black_surface_retain12(Surface12 *s) {
    ++s->aliases;
}

// Only transfers move a texture that no draw or dispatch can write.
static unsigned resident_tier12(const Surface12 *s) {
    return !(s->usage & (VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_STORAGE_BIT |
                         VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT));
}

static void settle_image12(Gpu *g, Surface12 *s) {
    if (!s->moved)
        return;
    Surface12 *last = g->moved_images12[--g->moved_count12];
    g->moved_images12[s->moved - 1] = last;
    last->moved = s->moved;
    s->moved = 0;
}

// Nothing says which of the images left over the guest will use.
static void claim_images12(Gpu *g, Surface12 *images, const Surface12 *owner) {
    for (Surface12 *s = images; s; s = s->beside)
        if (s->inactive && !s->claimed && (!owner || share_bytes12(s, owner))) {
            s->claimed = 1;
            move_image12(g, s);
        }
}

void black_surface_release12(Gpu *g, Surface12 *s) {
    if (s->aliases) {
        --s->aliases;
        return;
    }
    if (s->placed && !s->inactive) {
        s->inactive = 1;
        if (count_image12(s, 0))
            claim_images12(g, s->placed->images, s);
    }
    VkClearValue discarded;
    take_clear(g, &s->target, &discarded);
    if (s->target.open) {
        end_draw(g);
        close_windows12(g);
    }
    if (s == g->exchange.surface)
        leave_exchange12(g);
    if (selected_color12(g, s) || g->draw_depth12 == s)
        select_surface(g, NULL, NULL);
    const int resident = s->resident != 0;
    // A view of several slices names only one of them.
    for (uint32_t i = 0; s->slices && !s->slices->released && i < s->slices->count; ++i)
        if (s->slices->list[i])
            release_resident12(g, s->slices->list[i]);
    if (s->slices)
        s->slices->released = 1;
    if (resident) {
        release_resident12(g, s);
        unsigned tier = resident_tier12(s);
        Surface12 *last = g->resident_images12[tier].list[--g->resident_images12[tier].count];
        g->resident_images12[tier].list[s->resident - 1] = last;
        last->resident = s->resident;
        s->resident = 0;
        s->target.named = NULL;
        settle_image12(g, s);
    }
    *s->prev = s->next;
    if (s->next)
        s->next->prev = s->prev;
    if (in_flight(g, s->batch) || (resident && !idle(g))) {
        s->next = g->retired_surfaces12;
        g->retired_surfaces12 = s;
    } else {
        destroy_surface12(g, s);
    }
}

static VkResult open_image12(const Gpu *g, VkImageType type, VkExtent3D extent, uint32_t levels, uint32_t layers,
                             uint32_t format, VkFormat vk, VkImageUsageFlags usage,
                             VkSampleCountFlagBits samples, VkImageCreateFlags flags, VkImage *out) {
    VkImageCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                              .flags = flags,
                              .imageType = type,
                              .format = vk,
                              .extent = extent,
                              .mipLevels = levels,
                              .arrayLayers = layers,
                              .samples = samples,
                              .tiling = VK_IMAGE_TILING_OPTIMAL,
                              .usage = usage};
    // Same members as compatible_view12, which every typed view must pass.
    VkFormat members[12];
    VkImageFormatListCreateInfo list = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_LIST_CREATE_INFO,
                                        .pViewFormats = members};
    SurfaceFormat12 base = surface_formats12[format];
    if (g->format_list12 && (flags & VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT) && base.primary != format &&
        dxgi_format12(base.primary) == vk) {
        for (uint32_t i = 0; i < FORMAT_COUNT12 && list.viewFormatCount < 9; ++i) {
            const SurfaceFormat12 *v = &surface_formats12[i];
            if (v->vk && v->primary == i && v->family == base.family) {
                uint32_t j = 0;
                while (j < list.viewFormatCount && members[j] != v->vk)
                    ++j;
                if (j == list.viewFormatCount)
                    members[list.viewFormatCount++] = v->vk;
            }
        }
        for (uint32_t i = 41; words12(format, usage, levels) && i <= 43; ++i)
            members[list.viewFormatCount++] = dxgi_format12(i);
        info.pNext = &list;
    } else if (g->format_list12 && srgb_view12(format) && dxgi_format12(format) == vk &&
               (flags & VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT)) {
        members[list.viewFormatCount++] = vk;
        members[list.viewFormatCount++] = dxgi_format12(srgb_view12(format));
        info.pNext = &list;
    }
    return black_create_image(g->physical, g->device, &info, out);
}

#include "drawn12.h"

static int allocate_layers12(Gpu *g, VkImageType type, VkExtent3D extent, uint32_t levels, uint32_t layers,
                             uint32_t format, VkFormat vk, VkImageUsageFlags usage,
                             VkSampleCountFlagBits samples, VkImageCreateFlags flags,
                             VkDeviceSize max_size, Surface12 **out) {
    int parts = layers > 1 || (levels > 1 && depth_format12(vk));
    Surface12 *s = calloc(1, sizeof(*s) + (parts ? layers * levels : 0));
    if (!s)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    s->extent = extent;
    s->type = type;
    s->samples = samples;
    s->target.levels = levels;
    s->layers = layers;
    s->missing_mips = !parts && levels > 1 ? (1u << levels) - 1 : 0;
    s->format = vk;
    s->format12 = format;
    s->usage = usage;
    int rc = open_image12(g, type, extent, levels, layers, format, vk, usage, samples, flags, &s->target.image);
    if (rc == VK_SUCCESS) {
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(g->device, s->target.image, &req);
        const VkDeviceSize limit = g->place12.heap ? g->place12.limit : 0;
        if (req.size > max_size)
            rc = VK_ERROR_FEATURE_NOT_PRESENT;
        else if (enter_heap12(g, req, s))
            rc = VK_SUCCESS;
        else if (req.size <= IMAGE_LIMIT12 &&
                 (rc = place_image12(g, req, s)) != VK_ERROR_OUT_OF_DEVICE_MEMORY) {
            if (rc == VK_SUCCESS)
                s->allocation_size = req.size;
        } else {
            // Even a small image may need its own allocation if neither
            // an entire block nor a compatible gap is available.
            rc = allocate_on_heap(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT,
                                  &s->target.texture, &s->allocation_heap);
            if (recover_memory(g, rc, req.size, 0))
                rc = allocate_on_heap(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT,
                                      &s->target.texture, &s->allocation_heap);
            if (rc == VK_SUCCESS) {
                s->allocation_size = req.size;
                account_memory12(g->adapter, s->allocation_heap, req.size);
            }
        }
        if (getenv("BLACK_IMAGE_STATS"))
            fprintf(stderr, "compat image12 %ux%ux%u levels=%u layers=%u samples=%u dxgi=%u vk=%d usage=%x flags=%x size=%llu align=%llu in=%s limit=%llu\n",
                    extent.width, extent.height, extent.depth, levels, layers, samples, format, vk, usage, flags,
                    (unsigned long long)req.size, (unsigned long long)req.alignment,
                    s->placed ? "heap" : s->block ? "block" : s->target.texture ? "own" : "none", (unsigned long long)limit);
    }
    if (rc == VK_SUCCESS)
        rc = vkBindImageMemory(g->device, s->target.image, image_memory12(s),
                               s->block_offset);
    s->views.create = flags;
    s->views.apart = rc == VK_SUCCESS && draws_apart12(g, s);
    if (rc == VK_SUCCESS && (usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)) {
        VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                      .image = s->target.image,
                                      .viewType = type == VK_IMAGE_TYPE_1D ? VK_IMAGE_VIEW_TYPE_1D : VK_IMAGE_VIEW_TYPE_2D,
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

enum { MAX_MIPS12 = 15 };

static TexelBlock surface_block12(uint32_t format) {
    SurfaceFormat12 f = surface_formats12[format];
    return (TexelBlock){f.bytes, f.dim};
}

// Shaders, passes and the resolve of several samples see such an image in either encoding.
static int srgb_views12(uint32_t format, uint32_t flags, uint32_t samples) {
    return srgb_view12(format) && ((flags & 9) != 8 || samples > 1);
}

// With bytes, only measures the image. That path has no effect on the device.
static int make_image12(Gpu *g, uint32_t dim, uint32_t w, uint32_t h, uint32_t slices,
                          uint32_t levels, uint32_t format, uint32_t flags, uint32_t samples,
                          VkDeviceSize *bytes, Surface12 **out) {
    if (!g || !g->device || dim < 2 || dim > 4 || !w || !h || !slices || !levels ||
        levels > MAX_MIPS12 || !samples || (samples & (samples - 1)) || !dxgi_format12(format))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    samples = physical_samples12(g, samples);
    SurfaceFormat12 f = surface_formats12[format];
    uint32_t layers = dim == 4 ? 1 : slices;
    VkExtent3D extent = {w, h, dim == 4 ? slices : 1};
    // The legacy single-layer 1D sampler lowers coordinates to a single row.
    VkImageType type = dim == 4 ? VK_IMAGE_TYPE_3D : VK_IMAGE_TYPE_2D;
    if (dim == 2 && (layers > 1 || (flags & 4)))
        type = VK_IMAGE_TYPE_1D;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    VkImageCreateFlags create = 0;
    VkFormat vk = attachment_format12(g->adapter, format);
    if (vk == VK_FORMAT_UNDEFINED)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (flags & 2) {
        if (format == 39)
            vk = VK_FORMAT_D32_SFLOAT;
        if (format == 53)
            vk = VK_FORMAT_D16_UNORM;
        usage |= VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
    } else if (f.primary != format || (format >= 103 && format <= 105) || format == 130 ||
               srgb_views12(format, flags, samples)) {
        create |= VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    }
    if (flags & 1)
        usage |= VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    if (flags & 4)
        usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    // A resolve reads the samples of an image that shaders cannot see.
    if (!(flags & 8) || samples > 1)
        usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    if (dim == 3 && w == h && layers >= 6 && samples == 1 && !(flags & 8))
        create |= VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT;
    if (dim == 4 && (flags & 1))
        create |= VK_IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT;
    const VkPhysicalDeviceLimits *limit = &g->adapter->limits;
    if ((flags & 3) && (w > limit->maxFramebufferWidth || h > limit->maxFramebufferHeight))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (format == 115 && !g->packed4444)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if ((usage & VK_IMAGE_USAGE_SAMPLED_BIT) && ((format >= 103 && format <= 105) || format == 130)) {
        unsigned pair = format == 130 ? 0 : format - 103;
        if (!g->adapter->sampled_planes[pair][0]) {
            // P010 stores its two planes in the same words as P016. DXGI
            // exposes R16 and RG16 SRVs. Require both typed views, then
            // validate the actual mutable image below before allocating it.
            if (format != 104 || !g->adapter->sampled_planes[2][0])
                return VK_ERROR_FORMAT_NOT_SUPPORTED;
            vk = dxgi_format12(105);
        }
    }
    int decode = g->adapter->decode_bc[format];
    if (decode) {
        if ((flags & 7) || samples != 1)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        vk = decoded_format12(format);
    }
    VkImageFormatProperties props;
    VkResult supported = black_image_properties(g->physical, vk, type,
        VK_IMAGE_TILING_OPTIMAL, usage, create, &props);
    // Some Metal devices expose only a single mip on native 1D images.
    if (type == VK_IMAGE_TYPE_1D && (supported != VK_SUCCESS || levels > props.maxMipLevels ||
        w > props.maxExtent.width || layers > props.maxArrayLayers || !(props.sampleCounts & samples))) {
        type = VK_IMAGE_TYPE_2D;
        supported = black_image_properties(g->physical, vk, type,
            VK_IMAGE_TILING_OPTIMAL, usage, create, &props);
    }
    if (supported != VK_SUCCESS || !(props.sampleCounts & samples) ||
        w > props.maxExtent.width || h > props.maxExtent.height || extent.depth > props.maxExtent.depth ||
        layers > props.maxArrayLayers || levels > props.maxMipLevels)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (bytes) {
        VkImage image;
        CHECK(open_image12(g, type, extent, levels, layers, format, vk, usage, samples, create, &image));
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(g->device, image, &req);
        vkDestroyImage(g->device, image, NULL);
        *bytes = req.size;
        return VK_SUCCESS;
    }
    if (!out)
        return VK_SUCCESS;
    if (gpu_gap_enabled && (flags & 3) && (uint64_t)w * h >= 65536)
        fprintf(stderr, "compat gpu_image width=%u height=%u dxgi=%u vk=%u usage=%u create=%u samples=%u "
                "levels=%u layers=%u\n", w, h, format, (unsigned)vk, (unsigned)usage, (unsigned)create,
                samples, levels, layers);
    CHECK(allocate_layers12(g, type, extent, levels, layers, format, vk, usage, samples,
                            create, props.maxResourceSize, out));
    (*out)->denied = !!(flags & 8);
    if (decode) {
        (*out)->bc = calloc(layers * levels, sizeof(uint8_t *));
        if (!(*out)->bc) {
            black_surface_release12(g, *out);
            *out = NULL;
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        }
    }
    return VK_SUCCESS;
}

// D3D12_RESOURCE_DESC as normalized by layout.rs, including the expanded mip count.
static int create_image12(Gpu *g, uint32_t dim, uint32_t w, uint32_t h, uint32_t slices,
                          uint32_t levels, uint32_t format, uint32_t flags, uint32_t samples,
                          Surface12 **out) {
    return make_image12(g, dim, w, h, slices, levels, format, flags, samples, NULL, out);
}

// The memory that the driver needs for a D3D12 texture description.
int black_image_bytes12(Gpu *g, const uint32_t *desc, uint64_t *out) {
    return make_image12(g, desc[0], desc[4], desc[6], desc[7] & 65535, desc[7] >> 16,
                        desc[8], desc[12], desc[9], out, NULL);
}

int black_image_create12(Gpu *g, const uint32_t *desc, Surface12 **out) {
    return create_image12(g, desc[0], desc[4], desc[6], desc[7] & 65535, desc[7] >> 16,
                          desc[8], desc[12], desc[9], out);
}

int black_image_slices12(Gpu *g, const uint32_t *desc, uint32_t count, Surface12 **out) {
    Surface12 *array;
    CHECK(create_image12(g, desc[0], desc[4], desc[6], count, 1, desc[8], desc[12], desc[9], &array));
    Slices12 *group = calloc(1, sizeof(*group) + count * sizeof(*group->list));
    int rc = group ? VK_SUCCESS : VK_ERROR_OUT_OF_HOST_MEMORY;
    if (group)
        group->count = count;
    for (uint32_t i = 0; rc == VK_SUCCESS && i < count; ++i) {
        Surface12 *s = calloc(1, sizeof(*s));
        if (!s) {
            rc = VK_ERROR_OUT_OF_HOST_MEMORY;
            break;
        }
        s->extent = array->extent;
        s->type = array->type;
        s->samples = array->samples;
        s->format = array->format;
        s->format12 = array->format12;
        s->usage = array->usage;
        s->denied = array->denied;
        s->layers = s->target.levels = 1;
        s->target.image = array->target.image;
        s->target.texture = array->target.texture;
        s->target.slice = i;
        s->allocation_heap = array->allocation_heap;
        s->allocation_size = array->allocation_size;
        s->block = array->block;
        s->block_offset = array->block_offset;
        join_heap12(array->placed, s, array->placed_size);
        s->slices = group;
        group->list[i] = out[i] = s;
        ++group->live;
        if (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) {
            VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                          .image = s->target.image, .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                          .format = s->format, .subresourceRange = dsv_range12(s)};
            rc = vkCreateImageView(g->device, &view, NULL, &s->target.view);
        }
        s->prev = &g->surfaces12;
        s->next = g->surfaces12;
        if (s->next)
            s->next->prev = &s->next;
        g->surfaces12 = s;
    }
    if (group && group->live) {
        // The slices own the image now.
        array->target.image = VK_NULL_HANDLE;
        array->target.texture = VK_NULL_HANDLE;
        array->allocation_size = 0;
        array->block = NULL;
    } else {
        free(group);
    }
    black_surface_release12(g, array);
    if (rc != VK_SUCCESS && group)
        for (uint32_t i = 0; i < count; ++i) {
            if (out[i])
                black_surface_release12(g, out[i]);
            out[i] = NULL;
        }
    return rc;
}

// Only standard 64 KiB blocks have a one-to-one D3D12 mapping. Metadata
// planes, opaque mip tails and nonstandard block shapes use the page table.
Surface12 *black_reserved_image12(Gpu *g, const uint32_t *d, const uint32_t *tile, uint32_t count) {
    int volume = d[0] == 4;
    if (!(volume ? g->sparse_volume12 : g->sparse_image12) ||
        !dxgi_format12(d[8]) || g->adapter->decode_bc[d[8]])
        return NULL;
    VkImageCreateFlags flags = VK_IMAGE_CREATE_SPARSE_BINDING_BIT | VK_IMAGE_CREATE_SPARSE_RESIDENCY_BIT;
    if (surface_formats12[d[8]].primary != d[8] || srgb_views12(d[8], d[12], 1))
        flags |= VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (d[12] & 1) usage |= VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    if (d[12] & 4) usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    if (!(d[12] & 8)) usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    uint32_t slices = d[7] & 65535, levels = d[7] >> 16, layers = volume ? 1 : slices;
    VkImageCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .flags = flags,
        .imageType = volume ? VK_IMAGE_TYPE_3D : VK_IMAGE_TYPE_2D, .format = dxgi_format12(d[8]),
        .extent = {d[4], d[6], volume ? slices : 1}, .mipLevels = levels,
        .arrayLayers = layers, .samples = 1, .tiling = VK_IMAGE_TILING_OPTIMAL, .usage = usage};
    VkImageFormatProperties props;
    if (black_image_properties(g->physical, info.format, info.imageType, info.tiling,
            usage, flags, &props) || props.maxMipLevels < levels || props.maxArrayLayers < layers ||
        props.maxExtent.width < d[4] || props.maxExtent.height < d[6] || props.maxExtent.depth < info.extent.depth)
        return NULL;
    Surface12 *s = calloc(1, sizeof(*s) + layers * levels);
    if (!s)
        return NULL;
    if (black_create_image(g->physical, g->device, &info, &s->target.image)) {
        free(s);
        return NULL;
    }
    VkSparseImageMemoryRequirements sparse;
    uint32_t n = 0;
    vkGetImageSparseMemoryRequirements(g->device, s->target.image, &n, NULL);
    if (n == 1) {
        vkGetImageSparseMemoryRequirements(g->device, s->target.image, &n, &sparse);
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(g->device, s->target.image, &req);
        VkExtent3D shape = sparse.formatProperties.imageGranularity;
        if (sparse.imageMipTailFirstLod >= levels && req.alignment == 65536 &&
            shape.width == tile[0] && shape.height == tile[1] && shape.depth == tile[2])
            s->sparse = sparse_pages12(req, count, shape);
    }
    if (!s->sparse) {
        destroy_surface12(g, s);
        return NULL;
    }
    s->extent = info.extent;
    s->type = info.imageType;
    s->samples = 1;
    s->target.levels = levels;
    s->layers = layers;
    s->format = info.format;
    s->format12 = d[8];
    s->usage = usage;
    s->prev = &g->surfaces12;
    s->next = g->surfaces12;
    if (s->next)
        s->next->prev = &s->next;
    return g->surfaces12 = s;
}

// The lab replay protocol passes scalar fields instead of a resource descriptor.
int black_msaa_create12(Gpu *g, uint32_t w, uint32_t h, uint32_t format, uint32_t flags,
                        uint32_t samples, Surface12 **out) {
    return create_image12(g, 3, w, h, 1, 1, format, flags, samples, out);
}

int black_surface_create12(Gpu *g, uint32_t w, uint32_t h, uint32_t format, uint32_t flags,
                           Surface12 **out) {
    return create_image12(g, 3, w, h, 1, 1, format, flags, 1, out);
}

int black_mip_create12(Gpu *g, uint32_t w, uint32_t h, uint32_t levels, uint32_t format,
                       uint32_t flags, Surface12 **out) {
    return create_image12(g, 3, w, h, 1, levels, format, flags, 1, out);
}

int black_volume_create12(Gpu *g, uint32_t w, uint32_t h, uint32_t depth, uint32_t format,
                          uint32_t flags, Surface12 **out) {
    return create_image12(g, 4, w, h, depth, 1, format, flags, 1, out);
}

// Images that a heap names keep one layout while D3D12 lets shaders read them.
// Tables ask for the same one: a draw that reads the image through its table
// next to one that uses the heap would otherwise change it back and forth, and
// each change ends the pass.
static VkImageLayout shader_layout12(const Surface12 *s) {
    return s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL :
           s->usage & VK_IMAGE_USAGE_STORAGE_BIT ? VK_IMAGE_LAYOUT_GENERAL :
                                                  VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
}

static VkImageLayout table_layout12(const Surface12 *s, int storage) {
    return storage ? VK_IMAGE_LAYOUT_GENERAL :
           s->resident ? shader_layout12(s) : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
}

// The first SRV may be bound well into a different pass. Do the layout
// change at the guest barrier while no pass is open, even if the producer
// was in an earlier batch. Only finish the producer when requested.
int black_surface_read12(Gpu *g, Surface12 *s, int rendered, int finish) {
    if (!g || !s || !g->recording || s->layers != 1 || s->missing_mips ||
        !readable12(s) || (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT))
        return VK_SUCCESS;
    if (rendered) {
        if (s->target.layout != VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL)
            return VK_SUCCESS;
        if (g->rendering) {
            if (!finish || s->batch != g->batch || !selected_color12(g, s))
                return VK_SUCCESS;
        } else if (s->batch == g->batch || trial_off12(TRIAL_SETTLE12) || s->inactive || s->target.whole ||
                   s->target.volume || s->swizzled || (g->tiles.pending && pending_clear(g, &s->target))) {
            return VK_SUCCESS;
        }
    } else if (g->rendering || s->batch != g->batch || s->target.layout != VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL) {
        return VK_SUCCESS;
    }
    const int writes = g->tracked_writes12;
    CHECK(prepare_image(g, &s->target, table_layout12(s, 0)));
    s->batch = g->batch; // Keep the image alive through the barrier, even if no draw reads it.
    g->tracked_writes12 = writes;
    return VK_SUCCESS;
}

// What samples.rs asks for: that a pass may resolve into an image that this batch
// has used, and that the samples go because nobody needs them after the resolve.
enum { RESOLVE_AGAIN12 = 1, RESOLVE_SPENT12 = 2 };

// Whether a draw of the open pass may read an image. Those that use a heap do not
// tell which ones they read, but none can read what its state hides from shaders.
static int read_by_pass12(const Gpu *g, const Surface12 *s) {
    const uint64_t first = g->draw->msaa.first;
    return s->reader >= first || (!s->hidden && g->blind12 >= first);
}

// The formats that a pass resolves on its own when it ends, as a transfer would.
static int tile_resolve12(uint32_t format) {
    return format == 28 || format == 87 || format == 10 || format == 24 || format == 26;
}

// Whether the open pass spans the whole image.
static int covered12(const Gpu *g, const Surface12 *s) {
    const VkExtent2D area = g->draw->area.extent;
    return s->extent.width == area.width && s->extent.height == area.height;
}

static int copy_samples12(Gpu *g, Surface12 *dst, Surface12 *src, const uint32_t *area);
static int draw_resolve12(Gpu *g, Surface12 *dst, Surface12 *src, uint32_t format, uint32_t mode,
                          uint32_t mip, uint32_t layer, const uint32_t *area);

// The modes are those of Direct3D 12. Nobody needs what `spent` holds after the open pass,
// if that is its depth. `dropped` tells whether the samples are gone. Both may be null.
int black_resolve_subresource12(Gpu *g, Surface12 *dst, Surface12 *src, uint32_t format, uint32_t mode, uint32_t sub,
                                const uint32_t *area, uint32_t hints, const Surface12 *spent, uint32_t *dropped) {
    enum { DECOMPRESS, MINIMUM, MAXIMUM, AVERAGE };
    if (g && dst)
        CHECK(own_image12(g, dst));
    if (!g || !src || src->samples == VK_SAMPLE_COUNT_1_BIT || src->layers != 1 || mode > AVERAGE)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const int transfer = mode == AVERAGE && src->format == dxgi_format12(format) &&
                         !(src->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) &&
                         (!dst || dst->format == src->format);
    if (!dst && (!transfer || sub || (format != 28 && format != 87)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (dst && ((dst->samples != VK_SAMPLE_COUNT_1_BIT) != (mode == DECOMPRESS) || dst->type != VK_IMAGE_TYPE_2D ||
                sub >= dst->target.levels * dst->layers))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t mip = dst ? sub % dst->target.levels : 0;
    uint32_t layer = dst ? sub / dst->target.levels : 0;
    VkExtent3D size = dst ? dst->extent : g->extent;
    size.width = mip_size(size.width, mip);
    size.height = mip_size(size.height, mip);
    Target *target = dst ? &dst->target : g->current;
    const uint32_t full[] = {0, 0, 0, 0, size.width, size.height};
    if (!area)
        area = full;
    if (!target->image || area[0] > src->extent.width || area[1] > src->extent.height ||
        area[2] > size.width || area[3] > size.height || !area[4] || !area[5] ||
        area[4] > src->extent.width - area[0] || area[5] > src->extent.height - area[1] ||
        area[4] > size.width - area[2] || area[5] > size.height - area[3])
        return VK_ERROR_INITIALIZATION_FAILED;
    if (mode == DECOMPRESS)
        return copy_samples12(g, dst, src, area);
    if (!transfer)
        return draw_resolve12(g, dst, src, format, mode, mip, layer, area);
    // Android presents RGBA8 even when the guest requested a BGRA8 swap chain.
    int blit = !dst && g->target_format != src->format;
    if (blit) {
        if (format != 87 || g->target_format != VK_FORMAT_R8G8B8A8_UNORM || !g->adapter->blit_bgra12)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (!g->resolve_bgra12)
            CHECK(black_surface_create12(g, size.width, size.height, format, 1, &g->resolve_bgra12));
        target = &g->resolve_bgra12->target;
    }
    if (trial_off12(TRIAL_SAMPLES12)) {
        hints = 0;
        spent = NULL;
    }
    const int again = (hints & RESOLVE_AGAIN12) && !pending_clear(g, target);
    if (g->rendering == 3 && src == g->draw_surface && covered12(g, src) && !blit && !sub &&
        tile_resolve12(format) && !memcmp(area, full, sizeof(full)) &&
        size.width == src->extent.width && size.height == src->extent.height &&
        g->draw->targets.layout.formats[0] == src->format &&
        (!dst || ((dst->batch != g->batch || again) && !read_by_pass12(g, dst) && dst->layers == 1 &&
                  dst->target.levels == 1 && (dst->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT))) &&
        !slice_view(g, target->image, target->slice, src->format, &target->view)) {
        Multisample *ms = &g->draw->msaa;
        VkCommandBuffer secondary = g->cmd;
        g->cmd = ms->primary;
        g->rendering = 0;
        int rc = prepare_image(g, target, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
        g->cmd = secondary;
        g->rendering = 3;
        if (!rc) {
            ms->color.resolveMode = VK_RESOLVE_MODE_AVERAGE_BIT;
            ms->color.resolveImageView = target->view;
            ms->color.resolveImageLayout = target->layout;
            if (hints & RESOLVE_SPENT12) {
                ms->color.storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
                ms->mask |= DROP_COLOR_OUT;
                if (dropped)
                    *dropped = 1;
            }
            if (spent && spent == g->draw_depth12 && !g->depth_read12) {
                ms->depth.storeOp = ms->stencil.storeOp = VK_ATTACHMENT_STORE_OP_DONT_CARE;
                ms->mask |= DROP_DEPTH_OUT;
            }
            if (dst)
                dst->batch = g->batch;
        }
        end_draw(g);
        return rc ? rc : g->tiles.error;
    }
    if (src->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
        CHECK(initialize_mips12(g, src, 1, 0));
    CHECK(prepare_image_access(g, &src->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
    if (dst)
        CHECK(prepare_transfer12(g, dst, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0));
    else
        CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    VkImageResolve region = {.srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, src->target.slice, 1},
                             .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, layer + target->slice, 1},
                             .srcOffset = {(int32_t)area[0], (int32_t)area[1], 0},
                             .dstOffset = {(int32_t)area[2], (int32_t)area[3], 0},
                             .extent = {area[4], area[5], 1}};
    ++g->stats.frame.ops.resolves;
    vkCmdResolveImage(g->cmd, src->target.image, src->target.layout, target->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                      1, &region);
    src->batch = g->batch;
    if (dst) {
        dst->batch = g->batch;
        dst->missing_mips &= ~(1u << mip);
    }
    if (blit) {
        CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
        CHECK(prepare(g, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
        VkOffset3D start = region.dstOffset;
        VkOffset3D end = {start.x + (int32_t)area[4], start.y + (int32_t)area[5], 1};
        VkImageBlit copy = {.srcSubresource = region.srcSubresource, .srcOffsets = {start, end},
                            .dstSubresource = region.dstSubresource, .dstOffsets = {start, end}};
        if (area[4] == g->extent.width && area[5] == g->extent.height)
            ++g->stats.frame.full_copies;
        vkCmdBlitImage(g->cmd, target->image, target->layout, g->current->image, g->current->layout,
                       1, &copy, VK_FILTER_NEAREST);
    }
    return VK_SUCCESS;
}

int black_surface_resolve12(Gpu *g, Surface12 *dst, Surface12 *src, uint32_t format) {
    return black_resolve_subresource12(g, dst, src, format, 3, 0, NULL, 0, NULL, NULL);
}

static int float_mips12(uint32_t format) {
    return format == 39 || format == 16 || format == 26 || format == 34 || format == 41 || format == 54;
}

static int volume_support12(Gpu *g, SurfaceFormat12 f, int storage, VkImageFormatProperties *limits) {
    VkImageUsageFlags usage = VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                              VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (storage) {
        VkFormatProperties props;
        black_format_properties(g->physical, sample_formats[f.primary].vk, &props);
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
            black_image_properties(g->physical, sample_formats[views[i]].vk,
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

// The list owns the views and is enough for ordinary images. Arrays may
// have thousands of views of individual layers. Index those by range and
// interpretation, leaving usage out because a superset can serve the caller.
typedef struct ViewIndex12 {
    uint32_t mask;
    View12 *slots[];
} ViewIndex12;

static uint32_t view_hash12(uint32_t format, VkImageSubresourceRange range, uint32_t mapping,
                            uint32_t min_lod) {
    uint32_t h = (range.baseArrayLayer * 0x9e3779b9u + range.baseMipLevel) * 31u + format;
    h = (h * 31u + range.levelCount) * 31u + range.layerCount;
    h = (h * 31u + mapping) * 0x85ebca6bu + min_lod;
    return h ^ (h >> 16);
}

static void index_view12(ViewIndex12 *index, View12 *v, int newest) {
    uint32_t i = view_hash12(v->format, v->range, v->mapping, v->min_lod) & index->mask;
    while (index->slots[i]) {
        // Keep the list's preference for the newest compatible view.
        if (newest) {
            View12 *old = index->slots[i];
            index->slots[i] = v;
            v = old;
        }
        i = (i + 1) & index->mask;
    }
    index->slots[i] = v;
}

static void add_view12(Views12 *views, View12 *v) {
    v->next = views->list;
    views->list = v;
    uint32_t n = ++views->count;
    ViewIndex12 *index = views->index;
    if (index && n <= 3 * ((index->mask + 1) / 4)) {
        index_view12(index, v, 1);
        return;
    }
    // If allocation fails the list still has every view. Retry at the
    // next power of two.
    if (!index && (n < 16 || (n & (n - 1))))
        return;
    uint32_t capacity = 2 * (index ? index->mask + 1 : n);
    free(index);
    index = views->index = calloc(1, sizeof(*index) + capacity * sizeof(v));
    if (index) {
        index->mask = capacity - 1;
        for (View12 *it = views->list; it; it = it->next)
            index_view12(index, it, 0);
    }
}

static int matches_view12(const View12 *v, VkImage image, uint32_t format, VkImageViewType type,
                          const VkImageSubresourceRange *range, VkImageUsageFlags usage,
                          uint32_t mapping, uint32_t min_lod) {
    return v->image == image && v->format == format && v->mapping == mapping && v->min_lod == min_lod &&
           v->type == type && (v->usage & usage) == usage && !memcmp(range, &v->range, sizeof(*range));
}

static inline VkImageView find_view12(Surface12 *s, VkImage image, uint32_t format, VkImageViewType type,
                                       VkImageSubresourceRange range, VkImageUsageFlags usage,
                                       uint32_t mapping, uint32_t min_lod) {
    View12 *head = s->views.list;
    if (!head)
        return VK_NULL_HANDLE;
    if (matches_view12(head, image, format, type, &range, usage, mapping, min_lod))
        return head->view;
    const ViewIndex12 *index = s->views.index;
    if (!index) {
        for (View12 *v = head->next; v; v = v->next)
            if (matches_view12(v, image, format, type, &range, usage, mapping, min_lod))
                return v->view;
    } else {
        uint32_t i = view_hash12(format, range, mapping, min_lod) & index->mask;
        for (View12 *v; (v = index->slots[i]); i = (i + 1) & index->mask)
            if (matches_view12(v, image, format, type, &range, usage, mapping, min_lod))
                return v->view;
    }
    return VK_NULL_HANDLE;
}

static VkImageViewType default_view12(const Surface12 *s) {
    if (s->type == VK_IMAGE_TYPE_3D)
        return VK_IMAGE_VIEW_TYPE_3D;
    if (s->type == VK_IMAGE_TYPE_1D)
        return s->layers > 1 ? VK_IMAGE_VIEW_TYPE_1D_ARRAY : VK_IMAGE_VIEW_TYPE_1D;
    return s->layers > 1 ? VK_IMAGE_VIEW_TYPE_2D_ARRAY : VK_IMAGE_VIEW_TYPE_2D;
}

// D3D12 packs three bits per component: a source component, zero or one.
static VkComponentMapping component_mapping12(VkComponentMapping base, uint32_t mapping) {
    if (!mapping)
        return base;
    const VkComponentSwizzle identity[4] = {VK_COMPONENT_SWIZZLE_R, VK_COMPONENT_SWIZZLE_G,
                                            VK_COMPONENT_SWIZZLE_B, VK_COMPONENT_SWIZZLE_A};
    VkComponentSwizzle from[6] = {base.r, base.g, base.b, base.a, VK_COMPONENT_SWIZZLE_ZERO, VK_COMPONENT_SWIZZLE_ONE};
    for (unsigned i = 0; i < 4; ++i)
        if (from[i] == VK_COMPONENT_SWIZZLE_IDENTITY)
            from[i] = identity[i];
    VkComponentSwizzle out[4];
    for (unsigned i = 0; i < 4; ++i) {
        unsigned source = (mapping >> (3 * i)) & 7;
        out[i] = from[source < 6 ? source : 4];
    }
    return (VkComponentMapping){out[0], out[1], out[2], out[3]};
}

// A zero mapping keeps every component in place.
static int mapped_view12(Gpu *g, Surface12 *s, uint32_t format, VkImageViewType type,
                         VkImageSubresourceRange range, VkImageUsageFlags usage, uint32_t mapping,
                         uint32_t min_lod, VkImageView *out) {
    if (!g || !s || !usage || (s->usage & usage) != usage || !dxgi_format12(format) ||
        range.baseMipLevel >= s->target.levels || !range.levelCount ||
        range.levelCount > s->target.levels - range.baseMipLevel)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    int volume = type == VK_IMAGE_VIEW_TYPE_3D && usage == VK_IMAGE_USAGE_STORAGE_BIT;
    uint32_t layers = s->type == VK_IMAGE_TYPE_3D && (type == VK_IMAGE_VIEW_TYPE_2D_ARRAY || volume)
        ? mip_size(s->extent.depth, range.baseMipLevel)
        : s->slices ? s->slices->count - s->target.slice : s->layers;
    if (range.baseArrayLayer >= layers || !range.layerCount || range.layerCount > layers - range.baseArrayLayer)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (type == VK_IMAGE_VIEW_TYPE_CUBE || type == VK_IMAGE_VIEW_TYPE_CUBE_ARRAY) {
        if (s->extent.width != s->extent.height || s->samples != 1 || range.layerCount % 6 ||
            (type == VK_IMAGE_VIEW_TYPE_CUBE_ARRAY ? !g->adapter->cube_array : range.layerCount != 6))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    VkFormat vk = s->bc ? decoded_format12(format) : dxgi_format12(format);
    int depth = (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) || s->format12 == 19 || s->format12 == 44;
    int planar = (s->format12 >= 103 && s->format12 <= 105) || s->format12 == 130;
    if (planar) {
        range.aspectMask = format == 61 || format == 56 ? VK_IMAGE_ASPECT_PLANE_0_BIT : VK_IMAGE_ASPECT_PLANE_1_BIT;
        if (s->format == dxgi_format12(104))
            vk = g->adapter->sampled_planes[1][format != 56];
    } else if (!compatible_view12(s->format12, format) &&
               !(usage == VK_IMAGE_USAGE_STORAGE_BIT && format >= 41 && format <= 43 &&
                 words12(s->format12, s->usage, s->target.levels))) {
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    } else if (s->swizzled) {
        vk = vk == VK_FORMAT_B8G8R8A8_SRGB ? VK_FORMAT_R8G8B8A8_SRGB : VK_FORMAT_R8G8B8A8_UNORM;
    } else if (depth) {
        vk = s->format;
        range.aspectMask = usage == VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT ? dsv_range12(s).aspectMask :
                           format == 22 || format == 47 ? VK_IMAGE_ASPECT_STENCIL_BIT : VK_IMAGE_ASPECT_DEPTH_BIT;
    }
    const VkImage image = usage == VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT ? drawn_image12(g, s) : s->target.image;
    *out = find_view12(s, image, format, type, range, usage, mapping, min_lod);
    if (*out)
        return VK_SUCCESS;
    int full = !min_lod && !mapping && type == default_view12(s) && range.layerCount == (s->slices ? 1 : layers) &&
               !range.baseArrayLayer && range.levelCount == s->target.levels;
    if (depth && usage == VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT && s->layers == 1 &&
        !range.baseMipLevel && s->target.view) {
        *out = s->target.view;
        return VK_SUCCESS;
    }
    VkImageViewUsageCreateInfo use = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO,
                                      .usage = usage};
    VkImageViewCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = image, .format = vk, .viewType = type,
                                  .subresourceRange = range};
    info.subresourceRange.baseArrayLayer += s->target.slice;
    info.subresourceRange.baseMipLevel += s->target.mip;
    if (vk != s->format) {
        VkFormatProperties props;
        black_format_properties(g->physical, vk, &props);
        VkFormatFeatureFlags need = usage == VK_IMAGE_USAGE_STORAGE_BIT ? VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT :
            usage == VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT ? VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT :
                                                         VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
        if (!(props.optimalTilingFeatures & need))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (g->catalog->api11)
            info.pNext = &use;
    }
    VkImageViewSlicedCreateInfoEXT slice = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_SLICED_CREATE_INFO_EXT,
        .sliceOffset = range.baseArrayLayer, .sliceCount = range.layerCount, .pNext = info.pNext};
    if (volume) {
        if (range.layerCount != layers) {
            if (!g->sliced3d)
                return VK_ERROR_FEATURE_NOT_PRESENT;
            info.pNext = &slice;
        }
        info.subresourceRange.baseArrayLayer = 0;
        info.subresourceRange.layerCount = 1;
    }
    if (usage == VK_IMAGE_USAGE_SAMPLED_BIT) {
        if (format == 65)
            info.components = (VkComponentMapping){VK_COMPONENT_SWIZZLE_ZERO, VK_COMPONENT_SWIZZLE_ZERO,
                                                   VK_COMPONENT_SWIZZLE_ZERO, VK_COMPONENT_SWIZZLE_R};
        else if (format == 88 || format == 93)
            info.components.a = VK_COMPONENT_SWIZZLE_ONE;
        else if (format == 22 || format == 47)
            info.components = (VkComponentMapping){VK_COMPONENT_SWIZZLE_ZERO, VK_COMPONENT_SWIZZLE_R,
                                                   VK_COMPONENT_SWIZZLE_ZERO, VK_COMPONENT_SWIZZLE_ONE};
        info.components = component_mapping12(info.components, mapping);
    }
    VkImageViewMinLodCreateInfoEXT lod = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_MIN_LOD_CREATE_INFO_EXT};
    if (min_lod) {
        memcpy(&lod.minLod, &min_lod, sizeof(float));
        lod.pNext = info.pNext;
        info.pNext = &lod;
    }
    View12 *v = calloc(1, sizeof(*v));
    if (!v)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int rc = vkCreateImageView(g->device, &info, NULL, &v->view);
    if (rc != VK_SUCCESS) {
        free(v);
        return rc;
    }
    v->range = range;
    v->format = format;
    v->mapping = mapping;
    v->min_lod = min_lod;
    v->type = type;
    v->usage = !mapping && !volume && type != VK_IMAGE_VIEW_TYPE_3D && vk == s->format && format != 65 && format != 88 && format != 93 ? s->usage : usage;
    v->image = image;
    add_view12(&s->views, v);
    *out = v->view;
    // Existing fixed-function draws address the two canonical full image views.
    if (full && !depth) {
        SurfaceFormat12 f = surface_formats12[s->format12];
        // Shaders may write through those, so they never name the drawn image.
        if (image != s->target.image)
            return format == f.primary && !s->target.view ? mapped_view12(g, s, format, type, range,
                VK_IMAGE_USAGE_SAMPLED_BIT, mapping, 0, &(VkImageView){0}) : VK_SUCCESS;
        if (format == f.primary && !s->target.view)
            s->target.view = v->view;
        if (format == f.alternate && !s->views.alternate)
            s->views.alternate = v->view;
    }
    return VK_SUCCESS;
}

static int image_view12(Gpu *g, Surface12 *s, uint32_t format, VkImageViewType type,
                        VkImageSubresourceRange range, VkImageUsageFlags usage, VkImageView *out) {
    return mapped_view12(g, s, format, type, range, usage, 0, 0, out);
}

static int shader_image_view12(Gpu *g, Surface12 *s, const uint32_t *desc, uint32_t mapping,
                               uint32_t min_lod, VkImageView *out) {
    uint32_t format = desc[0], dim = desc[1];
    VkImageUsageFlags usage = desc[6];
    VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, desc[2], desc[3], desc[4], desc[5]};
    VkImageViewType type;
    switch (dim) {
    case 2: type = s->type == VK_IMAGE_TYPE_1D ? VK_IMAGE_VIEW_TYPE_1D : VK_IMAGE_VIEW_TYPE_2D; break;
    case 3: type = s->type == VK_IMAGE_TYPE_1D ? VK_IMAGE_VIEW_TYPE_1D_ARRAY : VK_IMAGE_VIEW_TYPE_2D_ARRAY; break;
    case 4: case 6: type = VK_IMAGE_VIEW_TYPE_2D; break;
    case 5: case 7: type = VK_IMAGE_VIEW_TYPE_2D_ARRAY; break;
    case 8: type = usage == VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT ? VK_IMAGE_VIEW_TYPE_2D_ARRAY : VK_IMAGE_VIEW_TYPE_3D; break;
    case 9: type = VK_IMAGE_VIEW_TYPE_CUBE; break;
    case 10: type = VK_IMAGE_VIEW_TYPE_CUBE_ARRAY; break;
    default: return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (min_lod && g->view_min_lod12) {
        float clamp;
        memcpy(&clamp, &min_lod, sizeof(clamp));
        if (clamp > range.baseMipLevel + range.levelCount - 1) {
            if (!g->null12)
                return VK_ERROR_FEATURE_NOT_PRESENT;
            *out = VK_NULL_HANDLE;
            return VK_SUCCESS;
        }
    }
    return mapped_view12(g, s, format, type, range, usage, mapping, g->view_min_lod12 ? min_lod : 0, out);
}

int black_image_view12(Gpu *g, Surface12 *s, const uint32_t *desc) {
    // The portable path builds a compact volume only when a shader consumes the view.
    if (desc[1] == 8 && desc[6] == VK_IMAGE_USAGE_STORAGE_BIT && !g->sliced3d &&
        desc[5] != mip_size(s->extent.depth, desc[2]))
        return VK_SUCCESS;
    VkImageView view;
    int rc = shader_image_view12(g, s, desc, 0, 0, &view);
    if (rc)
        fprintf(stderr, "Vulkan image view failed format=%u view=%u type=%u usage=%u rc=%d\n",
                s->format12, desc[0], desc[1], desc[6], rc);
    return rc;
}

int black_surface_view12(Gpu *g, Surface12 *s, uint32_t format) {
    if (!s)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, 0, s->target.levels, 0, s->layers};
    VkImageUsageFlags usage = format == 20 || format == 40 || format == 45 || format == 55 ?
        VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT :
        s->usage & VK_IMAGE_USAGE_SAMPLED_BIT ? VK_IMAGE_USAGE_SAMPLED_BIT :
        s->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT ? VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT : VK_IMAGE_USAGE_STORAGE_BIT;
    VkImageView view;
    return image_view12(g, s, format, default_view12(s), range, usage, &view);
}

#include "slices12.h"
#include "windows12.h"

static void yield_alias12(Gpu *g, Surface12 *s) {
    VkClearValue dropped;
    take_clear(g, &s->target, &dropped);
    s->inactive = 1;
    s->claimed = 0;
}

// Hands heap memory from one image to another. As in D3D12, the image that
// takes over has no defined contents until the guest writes them. Returns one
// when an image has private memory, where the caller has to move the bytes.
// A barrier that names no image lets the guest use any of them.
int black_surface_alias12(Gpu *g, Surface12 *before, Surface12 *after) {
    if (after ? !after->placed : before && !before->placed)
        return 1;
    CHECK(begin(g));
    end_draw(g);
    if (!after && !before) {
        for (ImageHeap12 *h = g->image_heaps12; h; h = h->next)
            claim_images12(g, h->images, NULL);
    } else if (!after) {
        yield_alias12(g, before);
    } else {
        for (Surface12 *s = after->placed->images; s; s = s->beside)
            if (share_bytes12(s, after))
                yield_alias12(g, s);
        if (after->inactive) {
            VkClearValue dropped;
            take_clear(g, &after->target, &dropped);
            after->inactive = after->claimed = 0;
            after->target.layout = VK_IMAGE_LAYOUT_UNDEFINED;
            after->missing_mips = after->layers == 1 && !depth_parts12(after) && after->target.levels > 1 ? (1u << after->target.levels) - 1 : 0;
            if (after->layers > 1 || depth_parts12(after))
                memset(after->layouts, VK_IMAGE_LAYOUT_UNDEFINED, after->layers * after->target.levels);
            move_image12(g, after);
        }
    }
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                               .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT,
                               .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0,
                         1, &barrier, 0, NULL, 0, NULL);
    // The first layout change of the new owner writes the same memory. In one
    // merged barrier it would not wait for the last one of the old owner.
    if (pending_barrier.images)
        flush_pending(&pending_barrier, g->cmd);
    return VK_SUCCESS;
}

static float srgb12(float x) {
    return x <= 0.0031308f ? 12.92f * x : 1.055f * powf(x, 1.0f / 2.4f) - 0.055f;
}

int black_surface_clear_depth_stencil12(Gpu *g, Surface12 *s, uint32_t flags, float depth,
                                        uint32_t stencil) {
    if (!g || !s || !(s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) ||
        !flags || flags > 3 || ((flags & 1) && !(depth >= 0.0f && depth <= 1.0f)) ||
        ((flags & 2) && (!stencil_format(s->format) || stencil > 255)))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkClearDepthStencilValue value = {flags & 1 ? depth : 0.0f, flags & 2 ? stencil : 0};
    VkImageSubresourceRange both = dsv_range12(s), clear_range = both;
    if (s->target.whole)
        depth_window12(&s->target);
    // Both aspects share a layout. Preserve the untouched aspect after first use.
    if (s->target.layout != VK_IMAGE_LAYOUT_UNDEFINED)
        clear_range.aspectMask = (flags & 1 ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                                 (flags & 2 ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
    if (g->draw_depth12 == s)
        write_depth(g);
    if (g->rendering && g->draw_depth12 == s && !g->depth_read12 && covered12(g, s)) {
        VkClearAttachment clear = {.aspectMask = clear_range.aspectMask,
                                   .clearValue.depthStencil = value};
        VkClearRect rect = {.rect.extent = {s->extent.width, s->extent.height}, .layerCount = 1};
        clear_attachment(g, &clear, &rect);
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    int delayed = !s->target.whole && g->tiles.scope && g->rendering && g->draw_depth12 != s &&
                  clear_range.aspectMask == both.aspectMask && s->layers == 1 &&
                  s->target.levels == 1 && s->samples == VK_SAMPLE_COUNT_1_BIT;
    if (!delayed)
        end_draw(g);
    TileClear *pending = pending_clear(g, &s->target);
    if (pending) {
        pending->aspects |= clear_range.aspectMask;
        if (flags & 1)
            pending->value.depthStencil.depth = value.depth;
        if (flags & 2)
            pending->value.depthStencil.stencil = value.stencil;
        return VK_SUCCESS;
    }
    if ((clear_range.aspectMask == both.aspectMask || g->tiles.partial_depth) &&
        !s->target.whole && s->layers == 1 && s->target.levels == 1) {
        if (!delayed)
            transition_depth12(g, &s->target, both,
                             VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        queue_clear(g, &s->target, clear_range.aspectMask, both.aspectMask, (VkClearValue){.depthStencil = value});
        g->tiles.clears[g->tiles.pending - 1].delayed = delayed;
        g->tiles.clears[g->tiles.pending - 1].depth = s;
        s->batch = g->batch;
        return VK_SUCCESS;
    }
    transition_depth12(g, &s->target, both,
                     VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    vkCmdClearDepthStencilImage(g->cmd, s->target.image, s->target.layout, &value, 1, &clear_range);
    s->batch = g->batch;
    return VK_SUCCESS;
}

int black_surface_clear_depth12(Gpu *g, Surface12 *s, float depth) {
    return black_surface_clear_depth_stencil12(g, s, 1, depth, 0);
}

int black_clear_rects12(Gpu *g, Surface12 *s, uint32_t format, uint32_t flags,
                        const float value[4], const int32_t *rects, uint32_t n);

int black_surface_clear12(Gpu *g, Surface12 *s, uint32_t format, const float *color) {
    if (!s || !(s->usage & VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT) || !compatible_view12(s->format12, format))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const int srgb = format == 29 || format == 91 || format == 93;
    const VkFormat view = dxgi_format12(format);
    VkClearColorValue given, value;
    memcpy(given.float32, color, sizeof(given.float32));
    value = given;
    for (unsigned i = 0; i < 3 && srgb && view != s->format; i++)
        value.float32[i] = srgb12(value.float32[i]);
    // Only a pass clears in the format of another view, or gives any color to samples, see ones.h.
    // Zeros are the same in all of them. A BGRA surface in a display image is cleared as itself.
    const int zeros = !(given.uint32[0] | given.uint32[1] | given.uint32[2] | given.uint32[3]);
    const int other = !zeros && !srgb && view != (s->swizzled ? VK_FORMAT_B8G8R8A8_UNORM : s->format);
    // What follows this clear needs the store that the open pass dropped.
    if (g->rendering && g->tiles.dropped && s == g->draw_surface)
        end_draw(g);
    // A pass that a clear opened by itself has not begun, and clear_target adds to it.
    if (g->rendering && g->draw->targets.layout.samples && selected_color12(g, s) && s != g->draw_depth12) {
        unsigned i = 0;
        while (i < g->colors12.count && g->colors12.targets[i] != s)
            ++i;
        if (i < MAX_COLORS12 && g->tiles.idle & (1u << i)) {
            break_promise12(&g->tiles, 1u << i);
        } else if (i < g->draw->targets.layout.count && g->draw->targets.layout.formats[i] && covered12(g, s)) {
            // The pass turns the color into the format that it was opened with.
            const VkFormat open = g->draw->targets.layout.formats[i];
            if (open == view || zeros || (open == s->format && !other)) {
                VkClearAttachment clear = {.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT, .colorAttachment = i,
                                           .clearValue.color = open == view ? given : value};
                VkClearRect rect = {.rect = g->draw->area, .layerCount = 1};
                clear_attachment(g, &clear, &rect);
                return VK_SUCCESS;
            }
        }
        end_draw(g);
    }
    uint32_t texel[4];
    // A transfer would reach every slice of a volume.
    if (s->type != VK_IMAGE_TYPE_3D &&
        (other || s->target.volume || (s->samples != VK_SAMPLE_COUNT_1_BIT && several_formats12(s) &&
                                       lost_texel(g, s->format, &value, texel)))) {
        const int32_t all[] = {0, 0, (int32_t)s->extent.width, (int32_t)s->extent.height};
        return black_clear_rects12(g, s, format, 0, color, all, 1);
    }
    if (s->target.whole)
        return clear_window12(g, s, &value);
    clear_exchange12(g, s);
    if (s->target.levels == 1 && s->layers == 1 && s->type == VK_IMAGE_TYPE_2D)
        CHECK(queue_color(g, s, value.float32));
    else
        CHECK(clear_target(g, s, value.float32));
    define_level12(s);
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
                       surface_block12(s->format12);
    if (!block.bytes)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    CHECK(heap_texture12(g, s, subresource, block, h, offset, pitch, upload));
    s->batch = g->batch;
    return VK_SUCCESS;
}

int black_surface_texture12(Gpu *g, Surface12 *s, Heap12 *h, uint64_t offset, uint32_t pitch,
                            const void *upload) {
    return s ? black_surface_mip12(g, s, h, offset, pitch, upload, 0)
             : black_heap_texture12(g, h, offset, pitch, upload);
}

// The bytes of one texel in a plane of a depth image, or zero for other formats.
static uint32_t depth_bytes12(const Surface12 *s, int stencil) {
    if (stencil)
        return dsv_range12(s).aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT ? 1 : 0;
    return s->format == VK_FORMAT_D16_UNORM ? 2 : 4;
}

// The plane that a subresource names, and its texels in a buffer. The stencil planes of a
// depth image follow every mip and layer, and leave here with the number of their depth.
static TexelBlock plane12(const Surface12 *s, uint32_t *sub, VkImageAspectFlags *aspect) {
    *aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    if (!depth_image12(s))
        return surface_block12(s->format12);
    uint32_t n = s->target.levels * s->layers;
    int stencil = *sub >= n;
    *sub -= stencil ? n : 0;
    *aspect = stencil ? VK_IMAGE_ASPECT_STENCIL_BIT : VK_IMAGE_ASPECT_DEPTH_BIT;
    return (TexelBlock){depth_bytes12(s, stencil), 1};
}

// Vulkan only copies a depth or stencil plane from or to a buffer unless both
// images share a format, so the texels take a detour through a private buffer.
static int plane_copy12(Gpu *g, Surface12 *dst, uint32_t to, Surface12 *src, uint32_t from) {
    Surface12 *list[2] = {src, dst};
    uint32_t sub[2] = {from, to}, bytes[2], mip[2], layer[2];
    VkImageAspectFlags aspect[2];
    VkExtent3D size[2];
    for (unsigned i = 0; i < 2; ++i) {
        Surface12 *s = list[i];
        TexelBlock block = plane12(s, &sub[i], &aspect[i]);
        if (sub[i] >= s->target.levels * s->layers || s->bc || s->samples != VK_SAMPLE_COUNT_1_BIT ||
            block.dim != 1 || !block.bytes ||
            !(s->usage & (i ? VK_IMAGE_USAGE_TRANSFER_DST_BIT : VK_IMAGE_USAGE_TRANSFER_SRC_BIT)))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        bytes[i] = block.bytes;
        mip[i] = sub[i] % s->target.levels;
        layer[i] = sub[i] / s->target.levels;
        size[i] = (VkExtent3D){mip_size(s->extent.width, mip[i]), mip_size(s->extent.height, mip[i]),
                               mip_size(s->extent.depth, mip[i])};
    }
    if (bytes[0] != bytes[1] || memcmp(&size[0], &size[1], sizeof(*size)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint64_t need = (uint64_t)size[0].width * size[0].height * size[0].depth * bytes[0];
    need = (need + 65535) & ~(uint64_t)65535;
    if (g->plane_heap12 && g->plane_heap12->storage.size < need) {
        black_heap_release12(g, g->plane_heap12);
        g->plane_heap12 = NULL;
    }
    if (!g->plane_heap12)
        CHECK(black_heap_create12(g, DEFAULT12, need, 0, &g->plane_heap12));
    Heap12 *h = g->plane_heap12;
    for (unsigned i = 0; i < 2; ++i) {
        Surface12 *s = list[i];
        // Writing one plane must preserve the other, which shares its layout.
        if ((!i || depth_image12(s)) && undefined_part12(s, mip[i], layer[i]))
            CHECK(initialize_mips12(g, s, 1u << mip[i], layer[i]));
        VkImageLayout use = i ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        CHECK(prepare_transfer12(g, s, layer[i], mip[i], use, !i));
        VkBufferImageCopy copy = {.imageSubresource = {aspect[i], mip[i], layer[i] + s->target.slice, 1},
                                  .imageExtent = size[i]};
        access12(g, h, i ? VK_ACCESS_TRANSFER_READ_BIT : VK_ACCESS_TRANSFER_WRITE_BIT);
        if (i)
            vkCmdCopyBufferToImage(g->cmd, h->storage.buffer, s->target.image, use, 1, &copy);
        else
            vkCmdCopyImageToBuffer(g->cmd, s->target.image, use, h->storage.buffer, 1, &copy);
        s->batch = g->batch;
    }
    dst->missing_mips &= ~(1u << mip[1]);
    ++g->stats.frame.full_copies;
    return VK_SUCCESS;
}

// The mips of a single-layer image share one layout, so a copy between two of them
// needs the only layout that both sides accept.
static int shared_copy12(Gpu *g, Surface12 *dst, Surface12 *src, VkImageLayout *layouts) {
    layouts[0] = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    layouts[1] = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    if (src != dst || src->layers > 1 || depth_parts12(src))
        return VK_SUCCESS;
    layouts[0] = layouts[1] = VK_IMAGE_LAYOUT_GENERAL;
    return prepare_transfer12(g, src, 0, 0, VK_IMAGE_LAYOUT_GENERAL, 0);
}

int black_surface_copy12(Gpu *g, Surface12 *dst, uint32_t to, Surface12 *src, uint32_t from) {
    if (!g || !src || !dst || (src == dst && from == to) || !src->target.image || !dst->target.image)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (src->format != dst->format && (depth_image12(src) || depth_image12(dst)))
        return plane_copy12(g, dst, to, src, from);
    // The stencil plane follows every mip and layer of the depth plane.
    const int depth = depth_image12(src) && src->format == dst->format;
    const int packed = depth && (dsv_range12(src).aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT);
    uint32_t sources = src->target.levels * src->layers, targets = dst->target.levels * dst->layers;
    const int stencil = packed && from >= sources;
    if (packed) {
        if ((from >= sources) != (to >= targets))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
#ifdef __APPLE__
        // Metal texture blits copy both planes. Preserve the plane the guest left alone.
        if (src->format == VK_FORMAT_D32_SFLOAT_S8_UINT && src->samples == VK_SAMPLE_COUNT_1_BIT)
            return plane_copy12(g, dst, to, src, from);
#endif
        from -= stencil ? sources : 0;
        to -= stencil ? targets : 0;
    }
    if (from >= sources || to >= targets)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (src->samples != dst->samples || src->type != dst->type || !(src->usage & VK_IMAGE_USAGE_TRANSFER_SRC_BIT) ||
        !(dst->usage & VK_IMAGE_USAGE_TRANSFER_DST_BIT) ||
        (!depth && ((src->usage | dst->usage) & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    TexelBlock a = depth ? (TexelBlock){4, 1} : surface_block12(src->format12);
    TexelBlock b = depth ? a : surface_block12(dst->format12);
    uint32_t sl = from / src->target.levels, sm = from % src->target.levels;
    uint32_t dl = to / dst->target.levels, dm = to % dst->target.levels;
    VkExtent3D size = {mip_size(src->extent.width, sm), mip_size(src->extent.height, sm),
                       mip_size(src->extent.depth, sm)};
    if (!a.bytes || a.bytes != b.bytes || a.dim != b.dim || size.width != mip_size(dst->extent.width, dm) ||
        size.height != mip_size(dst->extent.height, dm) || size.depth != mip_size(dst->extent.depth, dm))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (src->bc || dst->bc) {
        if (!src->bc || !dst->bc)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        uint8_t *raw;
        size_t pitch, slice;
        CHECK(bc_bytes12(src, from, (VkOffset3D){0}, size, &raw, &pitch, &slice));
        return upload_bc12(g, dst, to, (VkOffset3D){0}, size, raw, pitch, slice);
    }
    if (undefined_part12(src, sm, sl))
        CHECK(initialize_mips12(g, src, 1u << sm, sl));
    if (packed && undefined_part12(dst, dm, dl))
        CHECK(initialize_mips12(g, dst, 1u << dm, dl));
    uint32_t missing = dst->missing_mips & (1u << dm);
    CHECK(prepare_transfer12(g, src, sl, sm, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
    CHECK(prepare_transfer12(g, dst, dl, dm, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, missing != 0));
    VkImageAspectFlags aspect = stencil ? VK_IMAGE_ASPECT_STENCIL_BIT :
                                depth ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT;
    VkImageCopy region = {.srcSubresource = {aspect, sm, sl + src->target.slice, 1},
                          .dstSubresource = {aspect, dm, dl + dst->target.slice, 1},
                          .extent = size};
    ++g->stats.frame.full_copies;
    VkImageLayout layouts[2];
    CHECK(shared_copy12(g, dst, src, layouts));
    vkCmdCopyImage(g->cmd, src->target.image, layouts[0], dst->target.image, layouts[1], 1, &region);
    dst->missing_mips &= ~missing;
    src->batch = dst->batch = g->batch;
    return VK_SUCCESS;
}

// Synchronize a dense reserved resource with the 64 KiB pages of its physical heap.
// r = subresource, XYZ texel origin, tile width, height and depth.
int black_tile12(Gpu *g, Surface12 *s, Heap12 *buffer, Heap12 *heap, uint64_t offset,
                 const uint32_t *r, int store) {
    if ((!s == !buffer) || (!heap && store))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (buffer) {
        if (heap)
            return store ? black_heap_copy12(g, heap, offset, buffer, r[1], r[4], NULL) :
                           black_heap_copy12(g, buffer, r[1], heap, offset, r[4], NULL);
        if (!r[4] || (uint64_t)r[1] + r[4] > buffer->storage.size)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(begin(g));
        end_draw(g);
        if (r[4] == buffer->storage.size)
            buffer->initialize = 0;
        access12(g, buffer, VK_ACCESS_TRANSFER_WRITE_BIT);
        vkCmdFillBuffer(g->cmd, buffer->storage.buffer, r[1], r[4], 0);
        return VK_SUCCESS;
    }
    if (!heap) {
        if (!g->zero_tile12)
            CHECK(black_heap_create12(g, DEFAULT12, 65536, 1, &g->zero_tile12));
        heap = g->zero_tile12;
    }
    uint32_t mip = r[0] % s->target.levels, layer = r[0] / s->target.levels;
    TexelBlock block = s->format == VK_FORMAT_D32_SFLOAT ? (TexelBlock){4, 1} : surface_block12(s->format12);
    if (!block.dim || !block.bytes || s->samples != 1 || layer >= s->layers ||
        offset % block.bytes || offset > heap->storage.size ||
        (uint64_t)blocks(r[4], block.dim) * blocks(r[5], block.dim) * r[6] * block.bytes > heap->storage.size - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t ext[3] = {s->extent.width, s->extent.height, s->extent.depth};
    for (unsigned j = 0; j < 3; j++) {
        uint32_t size = mip_size(ext[j], mip);
        if (r[j + 1] >= size)
            return VK_ERROR_INITIALIZATION_FAILED;
        ext[j] = size - r[j + 1];
        if (ext[j] > r[j + 4])
            ext[j] = r[j + 4];
    }
    VkBufferImageCopy copy = {.bufferOffset = offset, .bufferRowLength = blocks(r[4], block.dim) * block.dim,
        .bufferImageHeight = blocks(r[5], block.dim) * block.dim,
        .imageSubresource = {s->format == VK_FORMAT_D32_SFLOAT ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT, mip,
                             layer + s->target.slice, 1},
        .imageOffset = {(int32_t)r[1], (int32_t)r[2], (int32_t)r[3]},
        .imageExtent = {ext[0], ext[1], ext[2]}};
    if (s->bc) {
        uint32_t pitch = blocks(r[4], 4) * surface_formats12[s->format12].bytes;
        uint32_t rows = blocks(r[5], 4);
        if (store)
            return read_bc12(g, s, r[0], copy.imageOffset, copy.imageExtent, heap, offset, pitch, rows);
        return buffer_bc12(g, s, r[0], copy.imageOffset, copy.imageExtent, heap, offset, pitch, rows);
    }
    VkImageLayout layout = store ? VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL : VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    CHECK(prepare_transfer12(g, s, layer, mip, layout, 0));
    access12(g, heap, store ? VK_ACCESS_TRANSFER_WRITE_BIT : VK_ACCESS_TRANSFER_READ_BIT);
    if (store)
        vkCmdCopyImageToBuffer(g->cmd, s->target.image, layout, heap->storage.buffer, 1, &copy);
    else
        vkCmdCopyBufferToImage(g->cmd, heap->storage.buffer, s->target.image, layout, 1, &copy);
    s->missing_mips &= ~(1u << mip);
    s->batch = g->batch;
    return VK_SUCCESS;
}

// Single-slice D3D12 attachments have independent state and image handles.
// Gather only the requested range into an array framebuffer for a layered
// draw. The relative Layer built-in then addresses the correct physical slice.
static void layer_access12(Gpu *g, Surface12 *s, VkImageLayout layout) {
    if (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) {
        transition_depth12(g, &s->target, dsv_range12(s), layout);
    } else {
        VkImageMemoryBarrier barrier = image_transition(&s->target, layout);
        vkCmdPipelineBarrier(g->cmd, image_stage(g, s->target.layout), VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 0, NULL, 1, &barrier);
        s->target.layout = layout;
        move_image12(g, s);
    }
    s->batch = g->batch;
}

static void layer_copy12(Gpu *g, Surface12 *array, Surface12 *slice, uint32_t index, int scatter) {
    VkImageAspectFlags aspects = (array->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)
        ? dsv_range12(array).aspectMask : VK_IMAGE_ASPECT_COLOR_BIT;
    Surface12 *src = scatter ? array : slice, *dst = scatter ? slice : array;
    for (; aspects; aspects &= aspects - 1) {
        VkImageAspectFlags aspect = aspects & -aspects;
        const Target *t = &slice->target;
        const VkImageSubresourceLayers whole = {aspect, 0, index, 1};
        const VkImageSubresourceLayers part = {aspect, t->mip, t->volume ? 0 : t->slice, 1};
        const VkOffset3D at = {0, 0, t->volume ? (int32_t)t->slice : 0}, none = {0};
        VkImageCopy copy = {.srcSubresource = scatter ? whole : part, .srcOffset = scatter ? none : at,
                            .dstSubresource = scatter ? part : whole, .dstOffset = scatter ? at : none,
                            .extent = slice->extent};
        vkCmdCopyImage(g->cmd, src->target.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                       dst->target.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
    }
}

int black_join_layers12(Gpu *g, Surface12 *const *slices, uint32_t n, uint32_t format, Surface12 **out) {
    if (!g || !slices || !slices[0] || n < 2 || n > g->adapter->limits.maxFramebufferLayers)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    Surface12 *base = slices[0], *array = NULL;
    int depth = !!(base->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT);
    VkFormat vk = depth ? base->format : dxgi_format12(format);
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
        (depth ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT : VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT);
    CHECK(begin(g));
    end_draw(g);
    for (uint32_t i = 0; i < n; ++i) {
        Surface12 *s = slices[i];
        if (s)
            CHECK(own_image12(g, s));
        if (s && s->target.whole && n > sizeof(g->windows12) / sizeof(*g->windows12))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (!s || s->type != VK_IMAGE_TYPE_2D || s->layers != 1 || s->samples != base->samples ||
            s->format != base->format || memcmp(&s->extent, &base->extent, sizeof(s->extent)))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (depth) {
            if (s->target.whole)
                depth_window12(&s->target);
            if (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
                CHECK(black_surface_clear_depth12(g, s, 1.0f));
            flush_tile_target(g, &s->target);
            layer_access12(g, s, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
        } else {
            if (s->target.whole)
                CHECK(fill_window12(g, &s->target));
            else if (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
                CHECK(initialize_mips12(g, s, 1, 0));
            CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
        }
    }
    CHECK(allocate_layers12(g, VK_IMAGE_TYPE_2D, base->extent, 1, n, format, vk, usage,
                            base->samples, 0, UINT64_MAX, &array));
    array->target.attachment_layers = n;
    VkImageSubresourceRange range = depth ? dsv_range12(array) : rgba;
    range.layerCount = n;
    if (depth) {
        vkDestroyImageView(g->device, array->target.view, NULL);
        array->target.view = VK_NULL_HANDLE;
    }
    VkImageView view;
    int rc = image_view12(g, array, format, VK_IMAGE_VIEW_TYPE_2D_ARRAY, range,
                         depth ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT : VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,
                         &view);
    if (rc) {
        black_surface_release12(g, array);
        return rc;
    }
    array->target.view = view;
    layer_access12(g, array, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    for (uint32_t i = 0; i < n; ++i)
        layer_copy12(g, array, slices[i], i, 0);
    close_windows12(g);
    *out = array;
    return VK_SUCCESS;
}

void black_split_layers12(Gpu *g, Surface12 *array, Surface12 *const *slices) {
    end_draw(g);
    layer_access12(g, array, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
    for (uint32_t i = 0; i < array->layers; ++i) {
        if (slices[i]->target.whole && !depth_image12(slices[i]) && open_window12(g, &slices[i]->target))
            continue;
        layer_access12(g, slices[i], VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        layer_copy12(g, array, slices[i], i, 1);
    }
    close_windows12(g);
    black_surface_release12(g, array);
}
