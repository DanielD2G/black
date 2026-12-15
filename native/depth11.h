#pragma once

static const VkImageSubresourceRange depth_range11 = {
    VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT, 0, 1, 0, 1};

uint32_t black_gpu_depth_supported11(Gpu *g) { return g && g->adapter->depth11; }

uint32_t black_gpu_sampled_depth_supported11(Gpu *g, uint32_t width, uint32_t height) {
    if (!g || !g->adapter || !width || !height)
        return 0;
    const VkExtent2D extent = g->adapter->sampled_depth_extent11;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    return width <= extent.width && height <= extent.height &&
           width <= limits->maxFramebufferWidth && height <= limits->maxFramebufferHeight;
}

uint32_t black_gpu_depth_samples11(const Gpu *g, uint32_t samples) {
    return g && g->adapter && (samples == 2 || samples == 4 || samples == 8) &&
           (g->adapter->sampled_depth_counts11 & samples);
}

static int allocate_depth11(Gpu *g, Resource *r) {
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                               .flags = r->key.cube ? VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT : 0,
                               .imageType = VK_IMAGE_TYPE_2D,
                               .format = VK_FORMAT_D32_SFLOAT_S8_UINT,
                               .extent = {r->width, r->height, 1},
                               .mipLevels = 1,
                               .arrayLayers = r->key.layers,
                               .samples = (VkSampleCountFlagBits)r->key.samples,
                               .tiling = VK_IMAGE_TILING_OPTIMAL,
                               .usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
                                        VK_IMAGE_USAGE_TRANSFER_DST_BIT};
    if (r->key.attachment == 0x48)
        image.usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    CHECK(vkCreateImage(g->device, &image, NULL, &r->image));
    CHECK(bind_image11(g, r));
    VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = r->image,
                                  .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                  .format = image.format,
                                  .subresourceRange = depth_range11};
    return vkCreateImageView(g->device, &view, NULL, &r->view);
}

int black_gpu_depth11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t format,
                      uint32_t bind, uint32_t layers, uint32_t samples) {
    if (!g || !g->device || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (samples != 1 && (layers != 1 || !black_gpu_depth_samples11(g, samples) ||
                         !black_gpu_sampled_depth_supported11(g, width, height)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if ((format != 19 && format != 20) || !black_gpu_depth_supported11(g) ||
        (bind != 0x40 && !(bind == 0x48 && format == 19 &&
                           black_gpu_sampled_depth_supported11(g, width, height))))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    if (width > limits->maxImageDimension2D || height > limits->maxImageDimension2D ||
        width > limits->maxFramebufferWidth || height > limits->maxFramebufferHeight)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (layers != 1) {
        if (layers != 6 || bind != 0x48 || width != height ||
            width > limits->maxImageDimensionCube || layers > limits->maxImageArrayLayers)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        VkImageFormatProperties props;
        CHECK(vkGetPhysicalDeviceImageFormatProperties(g->physical, VK_FORMAT_D32_SFLOAT_S8_UINT,
              VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
              VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT,
              VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT, &props));
        if (props.maxArrayLayers < layers || props.maxExtent.width < width || props.maxExtent.height < height)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    Resource *r;
    ResourceKey key = {.kind = DEPTH_STENCIL, .width = width, .height = height,
                       .format = format, .attachment = bind, .layers = layers, .cube = layers == 6, .samples = samples};
    CHECK(resource(g, id, key, (size_t)width * height * 8 * layers * samples, &r));
    if (r->image)
        return VK_SUCCESS;
    r->width = width;
    r->height = height;
    r->format = VK_FORMAT_D32_SFLOAT_S8_UINT;
    int rc = allocate_depth11(g, r);
    if (rc != VK_SUCCESS) {
        destroy_resource(g, r);
        *r = (Resource){0};
    }
    return rc;
}

static Resource *depth_resource11(Gpu *g, uint32_t id) {
    if (!g->material || id >= g->material->count)
        return NULL;
    Resource *r = &g->material->objects[id];
    return r->key.kind == DEPTH_STENCIL && r->view ? r : NULL;
}

int black_gpu_depth_srv11(Gpu *g, uint32_t id, uint32_t source) {
    if (!g || id == source)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *texture = depth_resource11(g, source);
    if (!texture || texture->key.attachment != 0x48)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t layers = texture->key.layers;
    Resource *r;
    CHECK(resource(g, id, (ResourceKey){.kind = MIP_ALIAS}, 0, &r));
    int rc = texture_view(g, r, source, 0, 1, 0, layers, layers == 6 ? VIEW_CUBE : VIEW_2D);
    if (rc != VK_SUCCESS)
        *r = (Resource){0};
    return rc;
}

static int depth_view11(Gpu *g, Resource *r, VkImageView *out) {
    if (!g->depth_face11) {
        *out = r->view;
        return VK_SUCCESS;
    }
    Resource view = {0};
    CHECK(texture_view(g, &view, g->depth_id11, 0, 1, g->depth_face11, 1, VIEW_DEPTH_FACE));
    *out = view.view;
    return VK_SUCCESS;
}

int black_gpu_set_depth11(Gpu *g, uint32_t id, uint32_t face) {
    if (!g || !g->device)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = depth_resource11(g, id);
    if (id == UINT32_MAX ? face != 0 : (!r || face >= r->key.layers))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->depth_id11 != id || g->depth_face11 != face || g->draw_depth12) {
        g->depth_face11 = face;
        end_draw(g);
        g->draw_depth12 = NULL;
        g->depth_id11 = id;
    }
    return VK_SUCCESS;
}

static void transition_depth11(Gpu *g, Resource *r, VkImageLayout layout) {
    VkImageSubresourceRange range = depth_range11;
    range.layerCount = r->key.layers;
    transition_depth(g, r->image, &r->depth_layout, range, layout);
    r->referenced = g->batch;
}

int black_gpu_clear_depth11(Gpu *g, uint32_t id, uint32_t flags, float depth,
                            uint32_t stencil, uint32_t face) {
    if (!g || !flags || flags > 3 || ((flags & 1) && !(depth >= 0.0f && depth <= 1.0f)) ||
        ((flags & 2) && stencil > 255))
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = depth_resource11(g, id);
    if (!r || face >= r->key.layers)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkClearDepthStencilValue value = {flags & 1 ? depth : 1.0f, flags & 2 ? stencil : 0};
    VkImageSubresourceRange range = depth_range11;
    range.baseArrayLayer = face;
    if (r->depth_layout != VK_IMAGE_LAYOUT_UNDEFINED)
        range.aspectMask = (flags & 1 ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                           (flags & 2 ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
    if (g->rendering && g->depth_id11 == id && g->depth_face11 == face) {
        VkClearAttachment clear = {.aspectMask = range.aspectMask, .clearValue.depthStencil = value};
        VkClearRect rect = {.rect.extent = {r->width, r->height}, .layerCount = 1};
        vkCmdClearAttachments(g->cmd, 1, &clear, 1, &rect);
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    end_draw(g);
    // A cube SRV covers every face, including faces that have not yet been bound for drawing.
    if (r->key.cube && r->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED) {
        VkImageSubresourceRange all = depth_range11;
        all.layerCount = r->key.layers;
        VkClearDepthStencilValue initial = {1.0f, 0};
        transition_depth11(g, r, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        vkCmdClearDepthStencilImage(g->cmd, r->image, r->depth_layout, &initial, 1, &all);
        if (value.depth == 1.0f && !value.stencil)
            return VK_SUCCESS;
    }
    transition_depth11(g, r, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    vkCmdClearDepthStencilImage(g->cmd, r->image, r->depth_layout, &value, 1, &range);
    return VK_SUCCESS;
}

static int prepare_depth_reads11(Gpu *g, const Descriptors *set) {
    for (uint64_t mask = set->sampled_depth11; mask; mask &= mask - 1) {
        const Resource *view = &g->material->objects[set->ids[__builtin_ctzll(mask)]];
        uint32_t id = view->source;
        Resource *texture = depth_resource11(g, id);
        if (!texture || texture->serial > view->serial || g->depth_id11 == id)
            return VK_ERROR_INITIALIZATION_FAILED;
        if (texture->depth_layout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL)
            continue;
        CHECK(begin(g));
        end_draw(g);
        if (texture->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED)
            CHECK(black_gpu_clear_depth11(g, id, 3, 1.0f, 0, 0));
        transition_depth11(g, texture, VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL);
    }
    return VK_SUCCESS;
}
