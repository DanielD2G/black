#pragma once

// A game often draws its last pass offscreen and then copies that image to the
// back buffer unchanged. When the copy is proven exact, trade the two images:
// the finished one is presented and the other becomes the next offscreen image.
//
// The offscreen surface must then hold a display image. It gets one when the
// game clears it, because the previous contents are dead at that point. After a
// trade the surface logically still owns the pixels that are being presented.
// Until the game clears it, any other use copies them back first.
//
// Display images are always RGBA. A BGRA surface can live in one while shaders
// and attachments are its only users, because they see logical components. Any
// use that sees the bytes moves the surface to its own image for good.
enum { EXCHANGE_LEARN = 3, EXCHANGE_BACKOFF = 240 };

static int exchange_enabled12(void) {
    static int enabled = -1;
    if (enabled < 0) {
        const char *v = getenv("BLACK_EXCHANGE12");
        enabled = !v || strcmp(v, "0") != 0;
    }
    return enabled;
}

static void trade_images12(Target *a, Views12 *u, Target *b, Views12 *v) {
#define TRADE(x, y)                                                                                    \
    do {                                                                                               \
        __typeof__(x) old = x;                                                                         \
        x = y;                                                                                         \
        y = old;                                                                                       \
    } while (0)
    TRADE(a->image, b->image);
    TRADE(a->layout, b->layout);
    TRADE(a->texture, b->texture);
    TRADE(a->view, b->view);
    TRADE(a->alternate_view, b->alternate_view);
    TRADE(a->fb, b->fb);
    TRADE(a->alternate_fb, b->alternate_fb);
#ifdef __APPLE__
    TRADE(a->metal, b->metal);
#endif
#ifdef BLACK_DISPLAY
    TRADE(a->frame, b->frame);
    TRADE(a->foreign, b->foreign);
    TRADE(a->slot, b->slot);
#endif
    TRADE(*u, *v);
#undef TRADE
}

static void free_views12(Gpu *g, const Target *target, Views12 *views) {
    expire_all12(g);
    for (uint32_t i = 0; i < 2; ++i)
        if (views->srv[i])
            free_id12(g->material, views->srv[i] - 1);
    for (unsigned i = 0; i < 4; ++i)
        if (views->mapped_srv[i])
            free_id12(g->material, views->mapped_srv[i] - 1);
    free(views->index);
    while (views->list) {
        View12 *v = views->list;
        views->list = v->next;
        if (v->view != target->view && v->view != views->alternate)
            vkDestroyImageView(g->device, v->view, NULL);
        free(v);
    }
    vkDestroyImageView(g->device, views->alternate, NULL);
    memset(views, 0, sizeof(*views));
}

// The compositor may be reading the source.
static int copy_exchange12(Gpu *g, Target *from, Target *to, int blit) {
    CHECK(begin(g));
    end_draw(g);
    VkImageLayout layout = from->layout;
    VkImageMemoryBarrier in[2] = {image_transition(from, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL),
                                  image_transition(to, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL)};
    in[1].oldLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    VkImageMemoryBarrier out = in[0];
    out.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    out.newLayout = layout;
    out.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    out.dstAccessMask = image_access(layout);
#ifdef BLACK_DISPLAY
    if (from->foreign) {
        in[0].srcAccessMask = out.dstAccessMask = 0;
        in[0].srcQueueFamilyIndex = out.dstQueueFamilyIndex = VK_QUEUE_FAMILY_FOREIGN_EXT;
        in[0].dstQueueFamilyIndex = out.srcQueueFamilyIndex = g->family;
    }
#endif
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 0, NULL, 2, in);
    VkImageSubresourceLayers all = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
    if (blit) {
        VkOffset3D end = {(int32_t)g->extent.width, (int32_t)g->extent.height, 1};
        VkImageBlit copy = {.srcSubresource = all, .srcOffsets = {{0}, end},
                            .dstSubresource = all, .dstOffsets = {{0}, end}};
        vkCmdBlitImage(g->cmd, from->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, to->image,
                       VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy, VK_FILTER_NEAREST);
    } else {
        VkImageCopy copy = {.srcSubresource = all, .dstSubresource = all, .extent = g->extent};
        vkCmdCopyImage(g->cmd, from->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, to->image,
                       VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
    }
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                         0, 0, NULL, 0, NULL, 1, &out);
    to->layout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    g->exchange.surface->batch = g->batch;
    return VK_SUCCESS;
}

// Copy the presented pixels back to the surface.
static int restore_exchange12(Gpu *g) {
    Exchange12 *x = &g->exchange;
    Target *from = x->holder;
    x->holder = NULL;
    return copy_exchange12(g, from, &x->surface->target, 0);
}

// Move the surface and its pixels back to the image that it was created with.
static int retire_exchange12(Gpu *g) {
    Exchange12 *x = &g->exchange;
    if (x->displayable) {
        Target *from = x->holder ? x->holder : &x->surface->target;
        x->holder = NULL;
        CHECK(begin(g));
        if (g->tiles.pending)
            flush_tile_target(g, from);
        if (from->layout == VK_IMAGE_LAYOUT_UNDEFINED)
            x->spare.layout = VK_IMAGE_LAYOUT_UNDEFINED;
        else
            CHECK(copy_exchange12(g, from, &x->spare, x->surface->swizzled));
        end_draw(g);
    }
    leave_exchange12(g);
    return VK_SUCCESS;
}

static int own_image12(Gpu *g, Surface12 *s) {
    if (!s->swizzled)
        return VK_SUCCESS;
    s->pinned = 1;
    return retire_exchange12(g);
}

// The surface is about to be read or drawn over without a clear, or the
// presented image is about to change while the surface still owns its pixels.
static int touch_exchange12(Gpu *g, const Target *target, VkImageLayout layout) {
    Exchange12 *x = &g->exchange;
    if (!x->surface || (target != &x->surface->target && target != x->holder))
        return VK_SUCCESS;
    // Captures and scaling read the presented image without changing it.
    if (target == x->holder && layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL)
        return VK_SUCCESS;
    if (x->awaiting) {
        x->awaiting = 0;
        x->good = -EXCHANGE_BACKOFF;
    }
    if (target != x->holder && (layout == VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL ||
                                layout == VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL) && x->surface->swizzled)
        return own_image12(g, x->surface);
    return x->holder ? restore_exchange12(g) : VK_SUCCESS;
}

static int spare_exchange12(Gpu *g) {
    Exchange12 *x = &g->exchange;
    if (x->spare.image)
        return VK_SUCCESS;
#ifdef BLACK_DISPLAY
    // The compositor only accepts new buffers before the first frame.
    if (g->presenter)
        return VK_ERROR_INITIALIZATION_FAILED;
#endif
    Target *current = g->current;
    g->current = &x->spare;
    int rc = black_gpu_target(g, g->extent.width, g->extent.height);
    g->current = current;
    return rc;
}

// A full clear discards the contents, so this is the moment to change images.
static void clear_exchange12(Gpu *g, Surface12 *s) {
    Exchange12 *x = &g->exchange;
    if (s != x->surface || !x->awaiting)
        return;
    x->awaiting = 0;
    x->holder = NULL;
    if (x->good < EXCHANGE_LEARN)
        ++x->good;
    if (x->good < EXCHANGE_LEARN || x->displayable)
        return;
    if (spare_exchange12(g)) {
        x->good = INT32_MIN / 2;
        return;
    }
    if (selected_color12(g, s))
        end_draw(g);
    trade_images12(&s->target, &s->views, &x->spare, &x->spare_views);
    x->displayable = 1;
    s->swizzled = s->format != g->target_format;
    s->format = g->target_format;
}

static void leave_exchange12(Gpu *g) {
    Exchange12 *x = &g->exchange;
    if (x->displayable) {
        Surface12 *s = x->surface;
        trade_images12(&s->target, &s->views, &x->spare, &x->spare_views);
        if (s->swizzled)
            s->format = VK_FORMAT_B8G8R8A8_UNORM;
        s->swizzled = 0;
    }
    x->surface = NULL;
    x->holder = NULL;
    x->awaiting = x->good = x->displayable = x->misses = 0;
}

static int candidate12(const Gpu *g, const Surface12 *s) {
    VkImageUsageFlags usage = VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT |
                              VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_SAMPLED_BIT;
    return exchange_enabled12() && !g->upscale && s->type == VK_IMAGE_TYPE_2D && s->layers == 1 &&
           s->target.levels == 1 && s->samples == VK_SAMPLE_COUNT_1_BIT && !s->aliases && !s->sparse &&
           !s->slices && !s->placed && !s->resident && !s->bc && !s->pinned && !(s->usage & ~usage) &&
           (s->format == g->target_format ||
            (s->format == VK_FORMAT_B8G8R8A8_UNORM && g->target_format == VK_FORMAT_R8G8B8A8_UNORM &&
             (s->format12 == 87 || s->format12 == 90) && g->adapter->unblit_bgra12)) &&
           (g->mutable_swap || !surface_formats12[s->format12].alternate) &&
           s->extent.width == g->extent.width && s->extent.height == g->extent.height;
}

// Returns one when the images were traded and the draw must not run.
int black_final_copy12(Gpu *g, Surface12 *s) {
    Exchange12 *x = &g->exchange;
    if (!candidate12(g, s)) {
        if (g->stats.enabled && x->refused != s)
            fprintf(stderr, "compat exchange refused=%ux%u format=%u usage=%#x mutable=%d pinned=%d\n",
                    s->extent.width, s->extent.height, s->format12, s->usage, g->mutable_swap, s->pinned);
        x->refused = s;
        return 0;
    }
    if (s != x->surface) {
        if (x->surface && ++x->misses < EXCHANGE_LEARN)
            return 0;
        CHECK(retire_exchange12(g));
        x->surface = s;
    }
    x->misses = 0;
    if (!x->displayable || x->holder || x->good < EXCHANGE_LEARN)
        return 0;
    // Take the back buffer from the compositor, exactly as the draw would.
    VkClearValue unused;
    take_clear(g, g->current, &unused);
    CHECK(prepare(g, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));
    flush_tile_target(g, &s->target);
    end_draw(g);
    trade_images12(&s->target, &s->views, g->current, &x->slots[g->current - g->targets]);
    s->batch = g->batch;
    x->holder = g->current;
    x->awaiting = 1;
    ++x->traded;
    return 1;
}

// The draw ran. Watch what the game does next with its source.
void black_final_copied12(Gpu *g, Surface12 *s) {
    if (s == g->exchange.surface)
        g->exchange.awaiting = 1;
}

uint64_t black_exchanges12(const Gpu *g) { return g->exchange.traded; }

static void free_target(Gpu *g, Target *target);

static void free_exchange12(Gpu *g) {
    Exchange12 *x = &g->exchange;
    leave_exchange12(g);
    for (uint32_t i = 0; i < g->target_count; ++i)
        free_views12(g, &g->targets[i], &x->slots[i]);
    free_views12(g, &x->spare, &x->spare_views);
    vkDestroyFramebuffer(g->device, x->spare.fb, NULL);
    vkDestroyFramebuffer(g->device, x->spare.alternate_fb, NULL);
    vkDestroyImageView(g->device, x->spare.view, NULL);
    vkDestroyImageView(g->device, x->spare.alternate_view, NULL);
    free_target(g, &x->spare);
}
