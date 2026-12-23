#pragma once

// Each typeless depth format and its attachment view, in the order of `Adapter.depths11`.
static const uint32_t depth_formats11[DEPTH_FORMATS11][2] = {{19, 20}, {44, 45}, {39, 40}, {53, 55}};

static unsigned depth_class11(uint32_t format) {
    unsigned i = 0;
    while (i < DEPTH_FORMATS11 && format != depth_formats11[i][0] && format != depth_formats11[i][1])
        ++i;
    return i;
}

static const Depth11 *depth_caps11(const Gpu *g, uint32_t format) {
    unsigned i = depth_class11(format);
    return g && g->adapter && i < DEPTH_FORMATS11 && g->adapter->depths11[i].format ? &g->adapter->depths11[i] : NULL;
}

uint32_t black_gpu_depth_supported11(const Gpu *g, uint32_t format) { return depth_caps11(g, format) != NULL; }

uint32_t black_gpu_sampled_depth_supported11(const Gpu *g, uint32_t format, uint32_t width, uint32_t height) {
    const Depth11 *caps = depth_caps11(g, format);
    if (!caps || !width || !height)
        return 0;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    return width <= caps->extent.width && height <= caps->extent.height &&
           width <= limits->maxFramebufferWidth && height <= limits->maxFramebufferHeight;
}

uint32_t black_gpu_depth_samples11(const Gpu *g, uint32_t format, uint32_t samples) {
    const Depth11 *caps = depth_caps11(g, format);
    return caps && (samples == 2 || samples == 4 || samples == 8) && (caps->counts & samples);
}

static int allocate_depth11(Gpu *g, Resource *r) {
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                               .flags = r->key.cube ? VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT : 0,
                               .imageType = VK_IMAGE_TYPE_2D,
                               .format = r->format,
                               .extent = {r->width, r->height, 1},
                               .mipLevels = 1,
                               .arrayLayers = r->key.layers,
                               .samples = (VkSampleCountFlagBits)r->key.samples,
                               .tiling = VK_IMAGE_TILING_OPTIMAL,
                               .usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
                                        VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT};
    if (r->key.attachment == 0x48)
        image.usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    CHECK(black_create_image(g->physical, g->device, &image, &r->image));
    CHECK(bind_image11(g, r));
    VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = r->image,
                                  .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                  .format = image.format,
                                  .subresourceRange = depth_range11(r->format)};
    return vkCreateImageView(g->device, &view, NULL, &r->view);
}

int black_gpu_depth11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t format,
                      uint32_t bind, uint32_t layers, uint32_t samples) {
    if (!g || !g->device || !width || !height || width > 4096 || height > 4096)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (samples != 1 && (layers != 1 || !black_gpu_depth_samples11(g, format, samples) ||
                         !black_gpu_sampled_depth_supported11(g, format, width, height)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    const Depth11 *caps = depth_caps11(g, format);
    if (!caps || (bind != 0x40 && !(bind == 0x48 && format == depth_formats11[depth_class11(format)][0] &&
                           black_gpu_sampled_depth_supported11(g, format, width, height))))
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
        CHECK(black_image_properties(g->physical, caps->format,
              VK_IMAGE_TYPE_2D, VK_IMAGE_TILING_OPTIMAL, VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT |
              VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT,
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
    r->format = caps->format;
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

// A read-only depth attachment may be sampled by the draws that test it.
int black_gpu_set_depth11(Gpu *g, uint32_t id, uint32_t face, uint32_t read_only) {
    if (!g || !g->device)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = depth_resource11(g, id);
    if (id == UINT32_MAX ? face != 0 : (!r || face >= r->key.layers))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->depth_id11 != id || g->depth_face11 != face || g->depth_read11 != read_only || g->draw_depth12) {
        g->depth_face11 = face;
        g->depth_read11 = read_only;
        end_draw(g);
        g->draw_depth12 = NULL;
        g->depth_id11 = id;
    }
    return VK_SUCCESS;
}

static void transition_depth11(Gpu *g, Resource *r, VkImageLayout layout) {
    if (layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL)
        touch11(r);
    VkImageSubresourceRange range = depth_range11(r->format);
    range.layerCount = r->key.layers;
    transition_depth(g, r->image, &r->depth_layout, range, layout);
    r->referenced = g->batch;
}

static int join_depth11(Gpu *g, VkImageAspectFlags aspects, VkClearDepthStencilValue value);

static int has_clear_depth11(Gpu *g, Resource *r, uint32_t face) {
    return g->tiles.depth11.serial == r->serial && g->tiles.depth11.face == face;
}

static void flush_depth11(Gpu *g) {
    TileDevice *t = &g->tiles;
    if (!t->depth11.serial)
        return;
    Resource *r = depth_resource11(g, t->depth11.id);
    if (r && r->serial == t->depth11.serial) {
        end_draw(g);
        VkImageSubresourceRange range = {t->depth11.aspects, 0, 1, t->depth11.face, 1};
        transition_depth11(g, r, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        vkCmdClearDepthStencilImage(g->cmd, r->image, r->depth_layout, &t->depth11.value, 1, &range);
    }
    t->depth11.serial = 0;
}

int black_gpu_clear_depth11(Gpu *g, uint32_t id, uint32_t flags, float depth,
                            uint32_t stencil, uint32_t face) {
    if (!g || !flags || flags > 3 || ((flags & 1) && !(depth >= 0.0f && depth <= 1.0f)) ||
        ((flags & 2) && stencil > 255))
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = depth_resource11(g, id);
    if (!r || face >= r->key.layers)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkImageSubresourceRange range = depth_range11(r->format);
    if (!(range.aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT) && !(flags &= 1))
        return VK_SUCCESS;
    VkClearDepthStencilValue value = {flags & 1 ? depth : 1.0f, flags & 2 ? stencil : 0};
    range.baseArrayLayer = face;
    if (r->depth_layout != VK_IMAGE_LAYOUT_UNDEFINED)
        range.aspectMask = (flags & 1 ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                           (flags & 2 ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
    if (g->rendering && g->depth_id11 == id && g->depth_face11 == face && !g->depth_read11) {
        if (join_depth11(g, range.aspectMask, value))
            return VK_SUCCESS;
        VkClearAttachment clear = {.aspectMask = range.aspectMask, .clearValue.depthStencil = value};
        VkClearRect rect = {.rect.extent = {r->width, r->height}, .layerCount = 1};
        clear_attachment(g, &clear, &rect);
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    end_draw(g);
    if (has_clear_depth11(g, r, face)) {
        if (flags & 1)
            g->tiles.depth11.value.depth = value.depth;
        if (flags & 2)
            g->tiles.depth11.value.stencil = value.stencil;
        g->tiles.depth11.aspects |= range.aspectMask;
        return VK_SUCCESS;
    }
    flush_depth11(g);
    // A cube SRV covers every face, including faces that have not yet been bound for drawing.
    if (r->key.cube && r->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED) {
        VkImageSubresourceRange all = depth_range11(r->format);
        all.layerCount = r->key.layers;
        VkClearDepthStencilValue initial = {1.0f, 0};
        transition_depth11(g, r, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        vkCmdClearDepthStencilImage(g->cmd, r->image, r->depth_layout, &initial, 1, &all);
    }
    g->tiles.depth11.serial = r->serial;
    g->tiles.depth11.id = id;
    g->tiles.depth11.face = face;
    g->tiles.depth11.aspects = range.aspectMask;
    g->tiles.depth11.value = value;
    r->referenced = g->batch;
    return VK_SUCCESS;
}

// D3D11 copies depth in whole subresources, both planes at once.
int black_gpu_copy_depth11(Gpu *g, uint32_t from, uint32_t to, uint32_t src_layer, uint32_t dst_layer,
                           uint32_t layers) {
    Resource *src = depth_resource11(g, from), *dst = depth_resource11(g, to);
    if (!src || !dst || src == dst || src->format != dst->format || !layers ||
        src->width != dst->width || src->height != dst->height ||
        src->key.samples != dst->key.samples || src_layer >= src->key.layers || dst_layer >= dst->key.layers ||
        layers > src->key.layers - src_layer || layers > dst->key.layers - dst_layer)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    flush_depth11(g);
    if (src->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED) {
        CHECK(black_gpu_clear_depth11(g, from, 3, 1.0f, 0, src_layer));
        flush_depth11(g);
    }
    if (dst->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED && layers != dst->key.layers) {
        CHECK(black_gpu_clear_depth11(g, to, 3, 1.0f, 0, dst_layer));
        flush_depth11(g);
    }
    transition_depth11(g, src, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
    transition_depth11(g, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
    VkImageCopy copy = {.srcSubresource = {depth_range11(src->format).aspectMask, 0, src_layer, layers},
                        .dstSubresource = {depth_range11(src->format).aspectMask, 0, dst_layer, layers},
                        .extent = {src->width, src->height, 1}};
    vkCmdCopyImage(g->cmd, src->image, src->depth_layout, dst->image, dst->depth_layout, 1, &copy);
    return VK_SUCCESS;
}

static int prepare_depth_reads11(Gpu *g, const Descriptors *set) {
    for (uint64_t mask = set->sampled_depth11; mask; mask &= mask - 1) {
        const Resource *view = &g->material->objects[set->ids[__builtin_ctzll(mask)]];
        uint32_t id = view->source;
        Resource *texture = depth_resource11(g, id);
        if (!texture || texture->serial > view->serial ||
            (g->depth_id11 == id && !g->depth_read11))
            return VK_ERROR_INITIALIZATION_FAILED;
        if (g->tiles.depth11.serial == texture->serial)
            flush_depth11(g);
        if (texture->depth_layout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL)
            continue;
        CHECK(begin(g));
        end_draw(g);
        if (texture->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED) {
            CHECK(black_gpu_clear_depth11(g, id, 3, 1.0f, 0, 0));
            flush_depth11(g);
        }
        transition_depth11(g, texture, VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL);
    }
    return VK_SUCCESS;
}
