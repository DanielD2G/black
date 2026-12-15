#pragma once

static void transition_depth(Gpu *g, VkImage image, VkImageLayout *previous,
                             VkImageSubresourceRange range, VkImageLayout layout) {
    const VkPipelineStageFlags tests = VK_PIPELINE_STAGE_EARLY_FRAGMENT_TESTS_BIT |
                                       VK_PIPELINE_STAGE_LATE_FRAGMENT_TESTS_BIT;
    const VkAccessFlags reads = VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT |
                                VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT;
    const VkImageLayout sampled = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
    if (*previous == sampled && layout == sampled)
        return;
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
        barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_DEPTH_STENCIL_ATTACHMENT_READ_BIT;
    }
    vkCmdPipelineBarrier(g->cmd, src, dst, 0,
                         0, NULL, 0, NULL, 1, &barrier);
    *previous = layout;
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
        if (p->batch != g->batch)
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
    memcpy(views, colors, n * sizeof(*colors));
    views[n] = depth;
    VkFramebufferCreateInfo fb = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
                                  .renderPass = pass,
                                  .attachmentCount = n + !!depth,
                                  .pAttachments = views,
                                  .width = size.width,
                                  .height = size.height,
                                  .layers = 1};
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
