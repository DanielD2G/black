#pragma once

// A render target view of one mip, one layer or one slice of a larger image is a
// surface of its own, a window. It owns views but no memory. While a pass draws to
// it, the window keeps the layout of its part. When the pass ends, that part goes
// back to the layout that the tracking of the whole image names all along, so
// nothing else has to know which windows exist.

// Whether nothing has written this mip of a layer. The mips of a volume have one layer.
static int undefined_part12(const Surface12 *s, uint32_t mip, uint32_t layer) {
    if (s->layers > 1 || depth_parts12(s))
        return s->layouts[layer * s->target.levels + mip] == VK_IMAGE_LAYOUT_UNDEFINED;
    return s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED || (s->missing_mips >> mip & 1);
}

// Gives the part its zeros when a use will not cover all of it.
static int fill_window12(Gpu *g, Target *t) {
    if (t->open || !undefined_part12(t->whole, t->mip, t->slice))
        return VK_SUCCESS;
    return initialize_mips12(g, t->whole, 1u << t->mip, t->volume ? 0 : t->slice);
}

// The slices of a volume share one layout per mip, so windows on two of them move together.
static void share_window12(Gpu *g, const Target *t) {
    for (uint32_t i = 0; t->volume && i < g->open_windows12; ++i) {
        Target *o = g->windows12[i];
        if (o != t && o->whole == t->whole && o->mip == t->mip)
            o->layout = t->layout;
    }
}

static void close_windows12(Gpu *g) {
    while (g->open_windows12) {
        Target *t = g->windows12[--g->open_windows12];
        if (t->layout != t->rest) {
            VkImageMemoryBarrier barrier = image_transition(t, t->rest);
            vkCmdPipelineBarrier(g->cmd, image_stage(g, t->layout), image_stage(g, t->rest), 0, 0,
                                 NULL, 0, NULL, 1, &barrier);
            t->layout = t->rest;
            share_window12(g, t);
        }
        t->layout = VK_IMAGE_LAYOUT_UNDEFINED;
        t->open = 0;
    }
}

// Takes the part from the whole image. No pass is open here.
static int open_window12(Gpu *g, Target *t) {
    if (t->open)
        return VK_SUCCESS;
    if (g->open_windows12 == sizeof(g->windows12) / sizeof(*g->windows12))
        close_windows12(g);
    Surface12 *p = t->whole;
    // A mip of a volume has one layout for all its slices.
    if (t->volume)
        CHECK(fill_window12(g, t));
    const int fresh = undefined_part12(p, t->mip, t->slice);
    VkImageLayout *layout = &p->target.layout;
    const VkImageLayout wanted = p->usage & (VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_STORAGE_BIT)
        ? shader_layout12(p) : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    if (p->layers > 1) {
        uint8_t *state = &p->layouts[t->slice * p->target.levels + t->mip];
        if (fresh)
            *state = (uint8_t)wanted;
        t->rest = (VkImageLayout)*state;
    } else {
        if (*layout == VK_IMAGE_LAYOUT_UNDEFINED)
            CHECK(prepare_image(g, &p->target, wanted));
        p->missing_mips &= ~(1u << t->mip);
        t->rest = *layout;
    }
    t->layout = fresh ? VK_IMAGE_LAYOUT_UNDEFINED : t->rest;
    t->open = 1;
    for (uint32_t i = 0; t->volume && i < g->open_windows12; ++i)
        if (g->windows12[i]->whole == p && g->windows12[i]->mip == t->mip)
            t->layout = g->windows12[i]->layout;
    p->batch = g->batch;
    g->windows12[g->open_windows12++] = t;
    return VK_SUCCESS;
}

int black_image_window12(Gpu *g, Surface12 *p, uint32_t mip, uint32_t slice, Surface12 **out) {
    const int volume = p && p->type == VK_IMAGE_TYPE_3D;
    const VkImageUsageFlags attachments = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
    if (!p || !(p->usage & attachments) || p->bc || p->slices || p->target.whole ||
        p->samples != VK_SAMPLE_COUNT_1_BIT || mip >= p->target.levels ||
        slice >= (volume ? mip_size(p->extent.depth, mip) : p->layers))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    Surface12 *s = calloc(1, sizeof(*s));
    if (!s)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    s->extent = (VkExtent3D){mip_size(p->extent.width, mip), mip_size(p->extent.height, mip), 1};
    s->type = volume ? VK_IMAGE_TYPE_2D : p->type;
    s->samples = p->samples;
    s->format = p->format;
    s->format12 = p->format12;
    s->usage = (p->usage & attachments) | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    s->layers = s->target.levels = 1;
    s->pinned = 1;
    s->target.image = p->target.image;
    s->target.whole = p;
    s->target.mip = mip;
    s->target.slice = slice;
    s->target.volume = volume;
    if (depth_image12(p)) {
        VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
            .image = s->target.image, .viewType = default_view12(s), .format = s->format,
            .subresourceRange = dsv_range12(s)};
        int rc = vkCreateImageView(g->device, &view, NULL, &s->target.view);
        if (rc) {
            free(s);
            return rc;
        }
    }
    s->prev = &g->surfaces12;
    s->next = g->surfaces12;
    if (s->next)
        s->next->prev = &s->next;
    g->surfaces12 = *out = s;
    return VK_SUCCESS;
}

static int clear_window12(Gpu *g, Surface12 *s, const VkClearColorValue *value) {
    CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    clear_image(g, s->target.image, s->format, several_formats12(s), s->target.mip, s->target.slice, s->extent, value);
    close_windows12(g);
    s->batch = g->batch;
    return VK_SUCCESS;
}
