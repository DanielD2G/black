#pragma once

uint32_t black_gpu_color_supported11(Gpu *g, uint32_t format) {
    if (!g || !g->adapter)
        return 0;
    if (format == 9 || format == 10)
        return g->adapter->rgba16_extent11.width != 0;
    if (format == 27)
        return g->adapter->color11[0] && g->adapter->color11[1] &&
               black_gpu_sample_layout(g, 28).bytes && black_gpu_sample_layout(g, 29).bytes;
    return format == 29 && g->adapter->color11[1];
}

int black_gpu_attachment11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t format) {
    if (!g || !g->device || (g->material && id < g->material->count && g->material->objects[id].serial))
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t typed = format == 27 ? 28 : format;
    if (format == 9 || format == 10) {
        VkExtent2D max = g->adapter->rgba16_extent11;
        if (width > max.width || height > max.height ||
            width > g->adapter->limits.maxFramebufferWidth || height > g->adapter->limits.maxFramebufferHeight)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        typed = 10;
    } else if (format < 27 || format > 29 || !g->adapter->color11[format == 29] ||
               (format == 27 && (!g->adapter->color11[1] || !black_gpu_sample_layout(g, 29).bytes))) {
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    int rc = create_texture11(g, id, width, height, 0, typed, 1, 1, 0, 0, format);
    if (!g->material || id >= g->material->count)
        return rc;
    Resource *r = &g->material->objects[id];
    if (rc == VK_SUCCESS && !r->attachment) {
        r->attachment = calloc(1, sizeof(Target));
        if (r->attachment) {
            r->attachment->image = r->image;
            r->attachment->view = r->view;
        } else {
            rc = VK_ERROR_OUT_OF_HOST_MEMORY;
        }
    }
    if (rc != VK_SUCCESS && r->serial) {
        destroy_resource(g, r);
        *r = (Resource){0};
    }
    return rc;
}

static int color_view(Gpu *g, VkImage image, VkFormat format, VkImageView *out) {
    if (*out)
        return VK_SUCCESS;
    VkImageViewCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = image,
                                  .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                  .format = format,
                                  .subresourceRange = rgba};
    return vkCreateImageView(g->device, &info, NULL, out);
}

static int attachment_format11(Gpu *g, uint32_t id, uint32_t format, VkFormat *out) {
    if (!g->material || id >= g->material->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    const Resource *r = &g->material->objects[id];
    uint32_t base = r->key.attachment;
    if (!r->attachment || !((format == 10 && (base == 9 || base == 10)) ||
        ((format == 28 || format == 29) && (base == 27 || base == format))))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    *out = sample_formats[format].vk;
    return VK_SUCCESS;
}

int black_gpu_attachment_srv11(Gpu *g, uint32_t id, uint32_t source, uint32_t format) {
    if (!g || source == id)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkFormat vk;
    CHECK(attachment_format11(g, source, format, &vk));
    const Resource *texture = &g->material->objects[source];
    VkImageView view = texture->view;
    if (texture->format != vk) {
        CHECK(color_view(g, texture->image, vk, &texture->attachment->srgb_view));
        view = texture->attachment->srgb_view;
    }
    Resource *r;
    CHECK(resource(g, id, (ResourceKey){.kind = MIP_ALIAS}, 0, &r));
    r->source = source;
    r->range = (ViewRange){1, 0, 1, 1};
    r->view = view;
    return VK_SUCCESS;
}

int black_gpu_set_target11(Gpu *g, uint32_t id, uint32_t format) {
    if (!g || !g->device)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkFormat vk = VK_FORMAT_UNDEFINED;
    if (id != UINT32_MAX) {
        CHECK(attachment_format11(g, id, format, &vk));
    } else if (format == UINT32_MAX) {
        // VK_FORMAT_UNDEFINED selects the swap image. A depth-only pass has no color view.
        vk = VK_FORMAT_D32_SFLOAT_S8_UINT;
    } else if (format) {
        if (format == 29 && g->mutable_swap)
            vk = VK_FORMAT_R8G8B8A8_SRGB;
        else if (!((format == 28 && g->target_format == VK_FORMAT_R8G8B8A8_UNORM) ||
                   (format == 87 && g->target_format == VK_FORMAT_B8G8R8A8_UNORM)))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (g->draw_surface || g->draw_depth12 || g->colors11.count || g->target_id11 != id || g->format11 != vk) {
        end_draw(g);
        g->colors12.count = 0;
        g->draw_surface = NULL;
        g->draw_depth12 = NULL;
        g->colors11.count = 0;
        g->target_id11 = id;
        g->format11 = vk;
    }
    return VK_SUCCESS;
}

int black_gpu_set_colors11(Gpu *g, const uint32_t *pairs, uint32_t count) {
    if (!g || !g->device || !pairs || count < 2 || count > MAX_COLORS11 ||
        count > g->adapter->limits.maxColorAttachments ||
        count > g->adapter->limits.maxFragmentOutputAttachments)
        return VK_ERROR_INITIALIZATION_FAILED;
    Colors11 next = {.count = count};
    for (unsigned i = 0; i < count; ++i) {
        uint32_t id = next.ids[i] = pairs[2 * i];
        CHECK(attachment_format11(g, id, pairs[2 * i + 1], &next.formats[i]));
        Resource *r = &g->material->objects[id];
        Resource *first = &g->material->objects[next.ids[0]];
        if (r->width != first->width || r->height != first->height)
            return VK_ERROR_INITIALIZATION_FAILED;
        for (unsigned j = 0; j < i; ++j)
            if (id == next.ids[j])
                return VK_ERROR_INITIALIZATION_FAILED;
    }
    end_draw(g);
    g->colors12.count = 0;
    g->draw_surface = NULL;
    g->draw_depth12 = NULL;
    g->target_id11 = next.ids[0];
    g->format11 = next.formats[0];
    g->colors11 = next;
    return VK_SUCCESS;
}

static VkFormat draw_format(const Gpu *g) {
    if (g->format11)
        return g->format11;
    return g->draw_surface ? g->draw_surface->format : g->target_format;
}
