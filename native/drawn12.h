#pragma once

// An image that shaders can write as storage is slower to draw to, even if none
// does: in the same pass an Adreno 840 writes twice the memory and takes a third
// longer. Programs allow unordered access for most of their targets. A second
// image without that usage covers the same memory, and passes draw through it.
// Vulkan leaves its contents undefined. The driver lays out both alike, and yet
// a two channel target of a G-buffer sometimes loses blocks when a submission
// ends near its pass. The cause is not known, so only BLACK_DRAWN12=1 uses it.
static int draws_apart12(const Gpu *g, const Surface12 *s) {
    static int enabled = -1;
    if (enabled < 0) {
        const char *v = getenv("BLACK_DRAWN12");
        enabled = v && !strcmp(v, "1");
    }
    const VkImageUsageFlags all = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_STORAGE_BIT |
                                  VK_IMAGE_USAGE_SAMPLED_BIT;
    return enabled && g->tiles.adreno && (s->usage & all) == all && s->type == VK_IMAGE_TYPE_2D &&
           s->samples == VK_SAMPLE_COUNT_1_BIT && s->allocation_size + s->placed_size;
}

// The image to draw to. Without a second one that image is the only one.
static VkImage drawn_image12(Gpu *g, Surface12 *s) {
    Views12 *v = &s->views;
    if (!v->apart || trial_off12(TRIAL_DRAWN12))
        return s->target.image;
    if (v->drawn)
        return v->drawn;
    v->apart = 0;
    VkImage image;
    if (open_image12(g, s->type, s->extent, s->target.levels, s->layers, s->format12, s->format,
                     s->usage & ~VK_IMAGE_USAGE_STORAGE_BIT, s->samples, v->create, &image))
        return s->target.image;
    VkMemoryRequirements whole, drawn;
    vkGetImageMemoryRequirements(g->device, s->target.image, &whole);
    vkGetImageMemoryRequirements(g->device, image, &drawn);
    if (whole.size != drawn.size || whole.alignment != drawn.alignment ||
        whole.memoryTypeBits != drawn.memoryTypeBits ||
        vkBindImageMemory(g->device, image, image_memory12(s), s->block_offset)) {
        vkDestroyImage(g->device, image, NULL);
        return s->target.image;
    }
    if (getenv("BLACK_IMAGE_STATS"))
        fprintf(stderr, "compat image12 drawn %ux%u levels=%u layers=%u dxgi=%u\n", s->extent.width,
                s->extent.height, s->target.levels, s->layers, s->format12);
    v->apart = 1;
    return v->drawn = image;
}
