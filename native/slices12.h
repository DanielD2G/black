#pragma once

// Core Vulkan has no depth window on a storage image. Bind a compact 3D
// image so that shader coordinates and GetDimensions are relative to the UAV.
typedef struct SliceCopy12 {
    struct SliceCopy12 *next;
    Surface12 *parent, *window;
    uint32_t mip, first;
} SliceCopy12;

static VkImageCopy slice_region12(const SliceCopy12 *c, int write) {
    VkImageSubresourceLayers parent = {VK_IMAGE_ASPECT_COLOR_BIT, c->mip, 0, 1};
    VkImageSubresourceLayers window = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
    return (VkImageCopy){.srcSubresource = write ? window : parent,
        .dstSubresource = write ? parent : window,
        .srcOffset.z = write ? 0 : (int32_t)c->first,
        .dstOffset.z = write ? (int32_t)c->first : 0, .extent = c->window->extent};
}

static int new_slice12(Gpu *g, Surface12 *s, uint32_t mip, uint32_t first, uint32_t n,
                       int storage, SliceCopy12 *c) {
    if (!s || s->type != VK_IMAGE_TYPE_3D || !(s->usage & VK_IMAGE_USAGE_STORAGE_BIT) ||
        mip >= s->target.levels)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t depth = mip_size(s->extent.depth, mip);
    if (!n || first >= depth || n > depth - first)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkExtent3D extent = {mip_size(s->extent.width, mip), mip_size(s->extent.height, mip), n};
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    if (storage)
        usage |= VK_IMAGE_USAGE_STORAGE_BIT;
    *c = (SliceCopy12){.parent = s, .mip = mip, .first = first};
    return allocate_layers12(g, VK_IMAGE_TYPE_3D, extent, 1, 1, s->format12, s->format,
        usage, 1, s->format12 != surface_formats12[s->format12].primary ?
            VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0, UINT64_MAX, &c->window);
}

// Called immediately after dispatch or vkCmdEndRenderPass. Both images are
// already in this command buffer, so no new recording or allocation is needed.
static void store_slice12(Gpu *g, SliceCopy12 *c, const uint32_t *rects, uint32_t count) {
    Target *src = &c->window->target, *dst = &c->parent->target;
    VkImageMemoryBarrier barriers[] = {
        image_transition(src, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL),
        image_transition(dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL)};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 0, NULL, 2, barriers);
    src->layout = barriers[0].newLayout;
    dst->layout = barriers[1].newLayout;
    move_image12(g, c->parent);
    VkImageCopy copy = slice_region12(c, 1);
    if (!count) {
        ++g->stats.frame.full_copies;
        vkCmdCopyImage(g->cmd, src->image, src->layout, dst->image, dst->layout, 1, &copy);
    }
    for (uint32_t i = 0; i < count; ++i, rects += 4) {
        copy.srcOffset.x = copy.dstOffset.x = rects[0];
        copy.srcOffset.y = copy.dstOffset.y = rects[1];
        copy.extent.width = rects[2] - rects[0];
        copy.extent.height = rects[3] - rects[1];
        vkCmdCopyImage(g->cmd, src->image, src->layout, dst->image, dst->layout, 1, &copy);
    }
    c->parent->missing_mips &= ~(1u << c->mip);
    c->parent->batch = c->window->batch = g->batch;
    black_surface_release12(g, c->window);
}

static void discard_slices12(Gpu *g) {
    while (g->slice_copies) {
        SliceCopy12 *c = g->slice_copies;
        g->slice_copies = c->next;
        black_surface_release12(g, c->window);
        free(c);
    }
}

static void finish_slices12(Gpu *g) {
    while (g->slice_copies) {
        SliceCopy12 *c = g->slice_copies;
        g->slice_copies = c->next;
        store_slice12(g, c, NULL, 0);
        free(c);
    }
}

static int bind_slice12(Gpu *g, Surface12 *s, const uint32_t *d, VkDescriptorImageInfo *info) {
    uint32_t mip = d[2], first = d[4], n = d[5];
    VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, n};
    info->imageLayout = VK_IMAGE_LAYOUT_GENERAL;
    for (SliceCopy12 *c = g->slice_copies; c; c = c->next) {
        if (c->parent != s || c->mip != mip)
            continue;
        if (c->first == first && c->window->extent.depth == n)
            return image_view12(g, c->window, d[0], VK_IMAGE_VIEW_TYPE_3D, range,
                                VK_IMAGE_USAGE_STORAGE_BIT, &info->imageView);
        if (first < c->first + c->window->extent.depth && c->first < first + n)
            return VK_ERROR_FEATURE_NOT_PRESENT;
    }
    if (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED || (s->missing_mips & (1u << mip)))
        CHECK(initialize_mips12(g, s, 1u << mip, 0));
    CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
    SliceCopy12 *c = calloc(1, sizeof(*c));
    if (!c)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int rc = new_slice12(g, s, mip, first, n, 1, c);
    if (!rc)
        rc = image_view12(g, c->window, d[0], VK_IMAGE_VIEW_TYPE_3D, range,
                          VK_IMAGE_USAGE_STORAGE_BIT, &info->imageView);
    if (rc) {
        if (c->window)
            black_surface_release12(g, c->window);
        free(c);
        return rc;
    }
    Target *target = &c->window->target;
    CHECK(prepare_image(g, target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    VkImageCopy copy = slice_region12(c, 0);
    ++g->stats.frame.full_copies; // The entire compact view is transferred.
    vkCmdCopyImage(g->cmd, s->target.image, s->target.layout, target->image, target->layout, 1, &copy);
    s->batch = c->window->batch = g->batch;
    c->next = g->slice_copies;
    g->slice_copies = c;
    return prepare_image(g, target, VK_IMAGE_LAYOUT_GENERAL);
}

int black_clear_volume12(Gpu *g, Surface12 *s, const float *color, uint32_t first, uint32_t n,
                         uint32_t mip, const uint32_t *rects, uint32_t count) {
    if (!s || !color || !(s->usage & VK_IMAGE_USAGE_STORAGE_BIT) || s->type != VK_IMAGE_TYPE_3D ||
        mip >= s->target.levels)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    int partial = first || n != mip_size(s->extent.depth, mip) || count;
    if (partial && (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED || (s->missing_mips & (1u << mip))))
        CHECK(initialize_mips12(g, s, 1u << mip, 0));
    CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    SliceCopy12 c = {0};
    if (partial) {
        CHECK(new_slice12(g, s, mip, first, n, 0, &c));
        CHECK(prepare_image(g, &c.window->target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    }
    VkClearColorValue value;
    memcpy(value.float32, color, sizeof(value.float32));
    Target *target = c.window ? &c.window->target : &s->target;
    VkImageSubresourceRange range = rgba;
    range.baseMipLevel = c.window ? 0 : mip;
    vkCmdClearColorImage(g->cmd, target->image, target->layout, &value, 1, &range);
    if (c.window)
        store_slice12(g, &c, rects, count);
    s->missing_mips &= ~(1u << mip);
    s->batch = g->batch;
    return VK_SUCCESS;
}
