#pragma once

static VkImageSubresourceRange depth_range11(VkFormat format) {
    int stencil = format == VK_FORMAT_D32_SFLOAT_S8_UINT || format == VK_FORMAT_D24_UNORM_S8_UINT;
    return (VkImageSubresourceRange){
        VK_IMAGE_ASPECT_DEPTH_BIT | (stencil ? VK_IMAGE_ASPECT_STENCIL_BIT : 0), 0, 1, 0, 1};
}

static void transition_depth(Gpu *g, VkImage image, VkImageLayout *previous,
                             VkImageSubresourceRange range, VkImageLayout layout) {
    if (layout != VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL) {
        for (unsigned i = 0; i < g->tiles.pending; ++i) {
            Target *target = g->tiles.clears[i].target;
            if (target->image == image && target->slice == range.baseArrayLayer) {
                flush_tile_target(g, target);
                break;
            }
        }
    }
    const VkPipelineStageFlags tests = VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT |
                                       VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT;
    const VkAccessFlags reads = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT |
                                VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT;
    const VkImageLayout sampled = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
    if (*previous == sampled && layout == sampled)
        return;
    ++g->resident_images12[0].epoch;
    int transfer = layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL || layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    VkPipelineStageFlags dst = transfer ? VK_PIPELINE_STAGE_TRANSFER_BIT : tests;
    VkImageMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                                    .oldLayout = *previous,
                                    .newLayout = layout,
                                    .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                    .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                    .dstAccessMask = transfer ? VK_ACCESS_TRANSFER_WRITE_BIT : reads,
                                    .image = image,
                                    .subresourceRange = range};
    VkPipelineStageFlags src = VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT;
    if (layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL)
        barrier.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    if (*previous == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL) {
        src = VK_PIPELINE_STAGE_TRANSFER_BIT;
        barrier.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    } else if (*previous == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL) {
        src = VK_PIPELINE_STAGE_TRANSFER_BIT;
        barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    } else if (*previous == VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL) {
        src = tests;
        barrier.srcAccessMask = reads;
    } else if (*previous == sampled) {
        src = tests | g->adapter->shader_stages;
        barrier.srcAccessMask = reads | VK_ACCESS_SHADER_READ_BIT;
    }
    if (layout == sampled) {
        dst |= g->adapter->shader_stages;
        // The store of a pass that only reads the depth counts as a write.
        barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | reads;
    }
    vkCmdPipelineBarrier(g->cmd, src, dst, 0,
                         0, NULL, 0, NULL, 1, &barrier);
    *previous = layout;
}

static void transition_depth12(Gpu *g, Target *target, VkImageSubresourceRange range, VkImageLayout layout) {
    transition_depth(g, target->image, &target->layout, range, layout);
    move_image12(g, target->named);
}

// A framebuffer borrows its views. Evict it before any underlying image leaves the cache.
typedef struct DepthPair {
    struct DepthPair *next;
    VkImageView colors[MAX_COLORS12], depth;
    uint32_t count;
    VkFramebuffer fb;
    uint64_t batch;
} DepthPair;

static void discard_depth_pairs(Gpu *g, VkImageView view, VkImageView alternate) {
    DepthPair **link = &g->depth_pairs;
    while (*link) {
        DepthPair *p = *link;
        int remove = !view || p->depth == view;
        for (uint32_t i = 0; i < p->count; ++i)
            remove |= p->colors[i] == view || (alternate && p->colors[i] == alternate);
        if (remove) {
            *link = p->next;
            vkDestroyFramebuffer(g->device, p->fb, NULL);
            free(p);
        } else {
            link = &p->next;
        }
    }
}

// A null color is an unused slot. It takes part in the lookup, since the render
// pass depends on it, but not in the framebuffer.
static int shared_framebuffer(Gpu *g, const VkImageView *colors, uint32_t n, VkImageView depth,
                              VkExtent3D size, VkRenderPass pass, VkFramebuffer *out) {
    DepthPair **link = &g->depth_pairs;
    DepthPair **old = NULL;
    unsigned count = 0;
    while (*link) {
        DepthPair *p = *link;
        if (p->count == n && p->depth == depth && !memcmp(colors, p->colors, n * sizeof(*colors))) {
            *link = p->next;
            p->next = g->depth_pairs;
            g->depth_pairs = p;
            p->batch = g->batch;
            *out = p->fb;
            return VK_SUCCESS;
        }
        if (p->batch != g->batch && !is_held12(g, p->batch))
            old = link;
        ++count;
        link = &p->next;
    }
    DepthPair *p;
    if (count < 256) {
        p = malloc(sizeof(*p));
        if (!p)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
    } else {
        if (!old)
            return VK_ERROR_TOO_MANY_OBJECTS;
        p = *old;
        *old = p->next;
        vkDestroyFramebuffer(g->device, p->fb, NULL);
    }
    VkImageView views[MAX_COLORS12 + 1];
    uint32_t used = 0;
    for (uint32_t i = 0; i < n; ++i)
        if (colors[i])
            views[used++] = colors[i];
    views[used] = depth;
    VkFramebufferCreateInfo fb = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
                                  .renderPass = pass,
                                  .attachmentCount = used + !!depth,
                                  .pAttachments = views,
                                  .width = size.width,
                                  .height = size.height,
                                  .layers = g->draw_surface ? g->draw_surface->layers :
                                            g->draw_depth12 ? g->draw_depth12->layers : 1};
    VkResult rc = vkCreateFramebuffer(g->device, &fb, NULL, out);
    if (rc != VK_SUCCESS) {
        free(p);
        return rc;
    }
    *p = (DepthPair){.next = g->depth_pairs, .depth = depth, .count = n,
                     .fb = *out, .batch = g->batch};
    memcpy(p->colors, colors, n * sizeof(*colors));
    g->depth_pairs = p;
    return VK_SUCCESS;
}

static int depth_framebuffer(Gpu *g, VkImageView color, VkImageView depth, VkExtent3D size,
                             VkRenderPass pass, VkFramebuffer *out) {
    return shared_framebuffer(g, &color, !!color, depth, size, pass, out);
}
