#pragma once

// Replay a deferred clear using the same format conversion and device
// workarounds as an ordinary transfer clear.
static int initial_clear11(Gpu *g, Resource *r) {
    CHECK(begin(g));
    end_draw(g);
    VkImageMemoryBarrier b = copy_transition(r, 0, 1, 0, 1, 1, 1);
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 0, NULL, 1, &b);
    clear_image(g, r->image, r->format, r->several, 0, 0, (VkExtent3D){r->width, r->height, 1},
                &r->attachment->clear_color11);
    b.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    b.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    b.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    b.newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, g->adapter->shader_stages,
                         0, 0, NULL, 0, NULL, 1, &b);
    mark_uploaded(r, 0, 1, 1);
    r->attachment->plain11 = 1;
    r->referenced = g->batch;
    ++g->material->replayed_clears11;
    return VK_SUCCESS;
}

uint32_t black_gpu_color_supported11(Gpu *g, uint32_t format) {
    if (!g || !g->adapter)
        return 0;
    uint32_t members[3], count = color_members11(format, members), caps = color_caps11(g, members[0]);
    // The linear and sRGB views of one image are interchangeable to a program.
    if (count >= 2 && (format == 27 || format == 90))
        caps &= color_caps11(g, members[1]);
    return caps;
}

// Whether the levels of a color texture can be made from its first one.
uint32_t black_gpu_mips_supported11(Gpu *g, uint32_t format) {
    uint32_t members[3];
    if (!black_gpu_color_supported11(g, format))
        return 0;
    color_members11(format, members);
    VkFilter filter;
    return blits11(g, sample_formats[members[0]].vk, &filter) && filter == VK_FILTER_LINEAR;
}

static VkImageView *attachment_view11(const Resource *r, uint32_t mip, VkFormat format) {
    Target *target = &r->attachment[mip];
    if (format == r->format)
        return &target->view;
    return format == VK_FORMAT_R8G8B8A8_SNORM ? &target->snorm_view11 : &target->alternate_view;
}

static int attachment_views11(Gpu *g, Resource *r) {
    // With several levels, the first draw makes a view of level zero alone.
    if (r->levels == 1)
        r->attachment->view = r->view;
    if (!r->key.storage)
        return VK_SUCCESS;
    uint32_t members[3], count = color_members11(r->key.attachment, members);
    for (uint32_t i = 1; i < count; ++i) {
        if (!color_caps11(g, members[i]))
            continue;
        VkFormat other = sample_formats[members[i]].vk;
        VkImageView *slot = attachment_view11(r, 0, other);
        if (*slot)
            continue;
        VkImageViewUsageCreateInfo usage = view_usage11(g, other, 1);
        VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                      .pNext = &usage,
                                      .image = r->image,
                                      .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                      .format = other,
                                      .subresourceRange = rgba};
        VkImageView handle;
        CHECK(vkCreateImageView(g->device, &view, NULL, &handle));
        *slot = handle;
    }
    return VK_SUCCESS;
}

int black_gpu_attachment11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t format,
                           uint32_t levels, uint32_t storage) {
    if (!g || !g->device || (g->material && id < g->material->count && g->material->objects[id].serial))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!black_gpu_color_supported11(g, format) || width > g->adapter->limits.maxFramebufferWidth ||
        height > g->adapter->limits.maxFramebufferHeight)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t members[3];
    color_members11(format, members);
    VkExtent2D max = g->adapter->rgba16_extent11;
    if (members[0] == 10 && (width > max.width || height > max.height))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    int rc = create_texture11(g, id, width, height, 0, members[0], levels, 1, 0,
                              storage ? format : 0, format);
    if (!g->material || id >= g->material->count)
        return rc;
    Resource *r = &g->material->objects[id];
    if (rc == VK_SUCCESS && !r->attachment) {
        r->attachment = calloc(levels, sizeof(Target));
        if (r->attachment) {
            for (uint32_t i = 0; i < levels; ++i) {
                r->attachment[i].image = r->image;
                r->attachment[i].mip = i;
            }
            if (!r->pending_image11)
                rc = attachment_views11(g, r);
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

static int level_view11(Gpu *g, VkImage image, uint32_t slice, uint32_t mip,
                        VkFormat format, VkImageView *out) {
    if (*out)
        return VK_SUCCESS;
    VkImageViewCreateInfo info = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = image,
                                  .viewType = VK_IMAGE_VIEW_TYPE_2D,
                                  .format = format,
                                  .subresourceRange = rgba};
    // Only offscreen D3D11 color targets use nonzero levels here.
    // An alternate format need not support all uses of the original image.
    VkImageViewUsageCreateInfo usage = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO,
                                        .usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT};
    if (mip)
        info.pNext = &usage;
    info.subresourceRange.baseArrayLayer = slice;
    info.subresourceRange.baseMipLevel = mip;
    return vkCreateImageView(g->device, &info, NULL, out);
}

static int slice_view(Gpu *g, VkImage image, uint32_t slice, VkFormat format, VkImageView *out) {
    return level_view11(g, image, slice, 0, format, out);
}

static int color_view(Gpu *g, VkImage image, VkFormat format, VkImageView *out) {
    return slice_view(g, image, 0, format, out);
}

static int attachment_format11(Gpu *g, uint32_t id, uint32_t format, VkFormat *out) {
    if (!g->material || id >= g->material->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    const Resource *r = &g->material->objects[id];
    if (!r->attachment && !(r->packed11 && r->key.attachment))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t members[3], count = color_members11(r->key.attachment, members);
    uint32_t i = 0;
    while (i < count && members[i] != format)
        ++i;
    if (i == count || !color_caps11(g, format))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    *out = sample_formats[format].vk;
    return VK_SUCCESS;
}

int black_gpu_attachment_srv11(Gpu *g, uint32_t id, uint32_t source, uint32_t format,
                               uint32_t base, uint32_t count) {
    if (!g || source == id)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkFormat vk;
    CHECK(attachment_format11(g, source, format, &vk));
    const Resource *texture = &g->material->objects[source];
    if (texture->levels > 1 || texture->pending_image11 || texture->packed11) {
        Resource *r;
        if (!count || base >= texture->levels || count > texture->levels - base)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(resource(g, id, (ResourceKey){.kind = MIP_ALIAS}, 0, &r));
        return settle11(g, r, texture_view_as(g, r, source, base, count, 0, 1, VIEW_2D, vk));
    }
    VkImageView view = texture->view;
    if (texture->format != vk) {
        VkImageView *slot = attachment_view11(texture, 0, vk);
        CHECK(color_view(g, texture->image, vk, slot));
        view = *slot;
    }
    Resource *r;
    CHECK(resource(g, id, (ResourceKey){.kind = MIP_ALIAS}, 0, &r));
    r->source = source;
    r->range = (ViewRange){1, 0, 1, 1};
    r->format = vk;
    r->view = view;
    return VK_SUCCESS;
}

int black_gpu_set_target11(Gpu *g, uint32_t id, uint32_t format, uint32_t mip) {
    if (!g || !g->device)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkFormat vk = VK_FORMAT_UNDEFINED;
    if (id != UINT32_MAX) {
        CHECK(attachment_format11(g, id, format, &vk));
        if (mip >= g->material->objects[id].levels)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(restore_texture11(g, id));
    } else if (mip) {
        return VK_ERROR_INITIALIZATION_FAILED;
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
    if (g->draw_surface || g->draw_depth12 || g->colors11.count || g->target_id11 != id ||
        g->target_mip11 != mip || g->format11 != vk) {
        leave_draw11(g);
        g->colors12.count = 0;
        g->draw_surface = NULL;
        g->draw_depth12 = NULL;
        g->colors11.count = 0;
        g->target_id11 = id;
        g->target_mip11 = mip;
        g->format11 = vk;
    }
    return VK_SUCCESS;
}

static uint32_t color_set11(Gpu *g, const Colors11 *colors) {
    uint32_t i = 0;
    while (i < g->color_set_count11 &&
           memcmp(g->color_sets11[i], colors->formats, sizeof(colors->formats)))
        ++i;
    if (i == g->color_set_count11 && i < MRT_SETS11)
        memcpy(g->color_sets11[g->color_set_count11++], colors->formats, sizeof(colors->formats));
    return i;
}

int black_gpu_set_colors11(Gpu *g, const uint32_t *pairs, const uint32_t *mips, uint32_t count) {
    if (!g || !g->device || !pairs || !mips || count < 2 || count > MAX_COLORS11 ||
        count > g->adapter->limits.maxColorAttachments ||
        count > g->adapter->limits.maxFragmentOutputAttachments)
        return VK_ERROR_INITIALIZATION_FAILED;
    Colors11 next = {.count = count};
    unsigned first = count;
    for (unsigned i = 0; i < count; ++i) {
        uint32_t id = next.ids[i] = pairs[2 * i];
        // An empty slot keeps its position, so the shader output numbers still match.
        if (id == UINT32_MAX)
            continue;
        CHECK(attachment_format11(g, id, pairs[2 * i + 1], &next.formats[i]));
        if (first == count)
            first = i;
        const Resource *r = &g->material->objects[id], *size = &g->material->objects[next.ids[first]];
        next.mips[i] = mips[i];
        if (mips[i] >= r->levels ||
            mip_size(r->width, mips[i]) != mip_size(size->width, mips[first]) ||
            mip_size(r->height, mips[i]) != mip_size(size->height, mips[first]))
            return VK_ERROR_INITIALIZATION_FAILED;
        for (unsigned j = 0; j < i; ++j)
            if (id == next.ids[j])
                return VK_ERROR_INITIALIZATION_FAILED;
    }
    if (first == count)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(restore_group11(g, next.ids, count));
    next.set = color_set11(g, &next);
    if (next.set == MRT_SETS11)
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (g->colors11.count == count && !memcmp(&g->colors11, &next, sizeof(next)))
        return VK_SUCCESS;
    leave_draw11(g);
    g->colors12.count = 0;
    g->draw_surface = NULL;
    g->draw_depth12 = NULL;
    g->target_id11 = next.ids[first];
    g->target_mip11 = next.mips[first];
    g->format11 = next.formats[first];
    g->colors11 = next;
    return VK_SUCCESS;
}

static VkFormat draw_format(const Gpu *g) {
    if (g->format11)
        return g->format11;
    return g->draw_surface ? g->draw_surface->format : g->target_format;
}
