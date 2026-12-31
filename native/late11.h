#pragma once

// Clears of D3D11 that wait for whoever needs them. Games clear a target, turn
// to another one and draw on the first much later, or clear a depth that no draw
// uses. A pass for each of those clears would write a whole image, and the pass
// that draws would read it back. A waiting clear costs nothing if it becomes
// the load operation of that pass, or if another one replaces it first.
//
// A depth has its list in tiles.h. The colors of textures have theirs here, and
// the image of the window uses the one of D3D12. Whatever is not a pass on the
// image goes through end_draw, which does the clears of the textures before
// anything else is recorded. The draws that sample a cleared texture ask for them.
// BLACK_LATE_CLEARS11=0 does every clear at once.

static ClearColor11 *late_color11(Gpu *g, uint32_t id) {
    for (unsigned i = 0; i < g->late_count11; ++i)
        if (g->late_colors11[i].id == id)
            return &g->late_colors11[i];
    return NULL;
}

static void drop_color11(Gpu *g, ClearColor11 *c) {
    *c = g->late_colors11[--g->late_count11];
}

// Outside a pass. The image and what is known of it are as if a pass had just ended.
static void do_clear_color11(Gpu *g, ClearColor11 *c) {
    const Resource *r = &g->material->objects[c->id];
    if (r->serial == c->serial) {
        VkImageMemoryBarrier barrier = copy_transition(r, 0, 1, 0, 1, 1, 0);
        const VkPipelineStageFlags shaders = g->adapter->shader_stages;
        vkCmdPipelineBarrier(g->cmd, shaders, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, 1, &barrier);
        clear_image(g, r->image, r->format, r->several, 0, 0, (VkExtent3D){r->width, r->height, 1}, &c->value.color);
        barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
        barrier.newLayout = barrier.oldLayout;
        barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, shaders, 0, 0, NULL, 0, NULL, 1, &barrier);
    }
    drop_color11(g, c);
}

static void flush_colors11(Gpu *g) {
    while (g->late_count11)
        do_clear_color11(g, g->late_colors11);
}

// The clear that a pass on this texture has to do, if its view agrees with it.
static int take_color11(Gpu *g, uint32_t id, VkFormat format, VkClearValue *value) {
    ClearColor11 *c = late_color11(g, id);
    if (!c)
        return 0;
    if (g->material->objects[id].serial == c->serial && c->format != format) {
        do_clear_color11(g, c);
        return 0;
    }
    // A texture that took the place of the cleared one starts empty.
    const int found = g->material->objects[id].serial == c->serial;
    if (found)
        *value = c->value;
    drop_color11(g, c);
    return found;
}

// Leaves for later the clears of a pass that nobody has drawn in.
static int postpone_pass11(Gpu *g) {
    Opening11 *o = g->draw ? &g->draw->opening : NULL;
    if (!g->tiles.late_clears11 || g->rendering != 1 || !o || !o->waiting)
        return 0;
    const Resource *objects = g->material ? g->material->objects : NULL;
    unsigned textures = 0;
    for (unsigned i = 0; i < o->colors; ++i) {
        if (!(o->mask & 1u << i))
            continue;
        // Deferred clears are keyed by texture and describe level zero only.
        if (g->colors11.count ? g->colors11.mips[i] : g->target_mip11)
            return 0;
        uint32_t id = o->ids[i];
        // A clear through another view of the format is not the one of the image.
        if (o->layout.formats[i] != (id == UINT32_MAX ? g->target_format : objects[id].format))
            return 0;
        textures += id != UINT32_MAX;
    }
    if (g->late_count11 + textures > CLEAR_COLORS11)
        return 0;
    const VkImageAspectFlags aspects = (o->mask & DEPTH_CLEAR ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                                       (o->mask & STENCIL_CLEAR ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
    if (aspects && !queue_depth11(g, o->depth_id, o->face, aspects, o->values[o->attachments - 1].depthStencil))
        return 0;
    unsigned at = 0;
    for (unsigned i = 0; i < o->colors; ++i) {
        if (!o->layout.formats[i])
            continue;
        const VkClearValue *value = &o->values[at++];
        if (!(o->mask & 1u << i))
            continue;
        if (o->ids[i] == UINT32_MAX)
            queue_clear(g, g->current, VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_ASPECT_COLOR_BIT, *value);
        else
            g->late_colors11[g->late_count11++] =
                (ClearColor11){objects[o->ids[i]].serial, o->ids[i], o->layout.formats[i], *value};
    }
    o->waiting = 0;
    g->rendering = 0;
    settle_targets11(g);
    return 1;
}

// Ends the pass because the program turns to another target. Clears can wait.
static void leave_draw_from11(Gpu *g, const char *caller) {
    if (postpone_pass11(g))
        return;
    const int opening = g->opening11;
    g->opening11 = 1;
    end_draw_from(g, caller);
    g->opening11 = opening;
}

// A waiting clear of a texture that the shaders of the next draw may read.
static ClearColor11 *late_read11(Gpu *g, const Descriptors *set, unsigned slots) {
    const Resource *objects = g->material->objects;
    for (unsigned i = 0; i < slots; ++i) {
        const Resource *r = &objects[set->ids[i]];
        ClearColor11 *c = late_color11(g, r->key.kind == MIP_ALIAS ? r->source : set->ids[i]);
        if (c)
            return c;
    }
    return NULL;
}

static void flush_reads11(Gpu *g, const Descriptors *set, unsigned slots) {
    for (ClearColor11 *c; (c = late_read11(g, set, slots));)
        do_clear_color11(g, c);
}
