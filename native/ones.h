#pragma once

// An image whose views may have several formats has the float format of its family, if there is
// one. Two kinds of clears do not get there right through vkCmdClearColorImage, and a copy
// writes their texels instead.
//
// Adreno's driver has short codes for zeros and for ones. The one for ones is of another format
// of the family, except with four channels: R32_SFLOAT reads 2.35e-38 and R16_SFLOAT is not a
// number. The one for zeros loses their sign, which is a bit of a view of integers. The clears
// of a pass are right.
//
// Bits of a view of integers or of normalized numbers may not be a number for a float. They
// come here as a float that begins with those bits, and drivers store others.
static uint32_t half_bits(uint32_t f) {
    const uint32_t sign = f >> 16 & 0x8000, fraction = f & 0x7fffff;
    const int exponent = (int)(f >> 23 & 255) - 112;
    if (exponent == 143 && fraction)
        return sign | 0x7c00 | (fraction >> 13 ? fraction >> 13 : 0x200);
    if (exponent > 30)
        return sign | 0x7c00;
    if (exponent > 0)
        return sign | (uint32_t)exponent << 10 | fraction >> 13;
    return exponent < -10 ? sign : sign | (fraction | 0x800000) >> (14 - exponent);
}

// The bytes of the texel that such a clear has to store, or zero if the driver can do it.
static uint32_t lost_texel(const Gpu *g, VkFormat format, const VkClearColorValue *color, uint32_t out[4]) {
    static const VkFormat formats[] = {VK_FORMAT_R16_SFLOAT, VK_FORMAT_R16G16_SFLOAT, VK_FORMAT_R16G16B16A16_SFLOAT,
                                       VK_FORMAT_R32_SFLOAT, VK_FORMAT_R32G32_SFLOAT, VK_FORMAT_R32G32B32A32_SFLOAT};
    unsigned at = 0;
    while (at < 6 && formats[at] != format)
        ++at;
    if (at == 6)
        return 0;
    const uint32_t channels = 1u << at % 3;
    const int half = at < 3;
    int ones = channels < 4, zeros = 1, odd = 0;
    uint32_t signs = 0;
    for (uint32_t i = 0; i < channels; ++i) {
        const uint32_t v = color->uint32[i];
        ones &= v == 0x3f800000;
        zeros &= !(v << 1);
        signs |= v;
        // Not a number. With 32 bits, only the signaling ones change.
        odd |= v << 1 > 0xff000000 && (half || !(v & 0x400000));
        if (half)
            ((uint16_t *)out)[i] = (uint16_t)half_bits(v);
        else
            out[i] = v;
    }
    const int coded = g->tiles.adreno && (ones || (zeros && signs));
    return coded || odd ? channels * (half ? 2 : 4) : 0;
}

// Writes a texel everywhere in a mip of one layer. The image is ready for a transfer.
static int fill_image(Gpu *g, VkImage image, uint32_t mip, uint32_t layer, VkExtent3D size,
                      const uint32_t *texel, uint32_t bytes) {
    enum { SPACE = 256 << 10, COPIES = 32 };
    // As many rows as fit, once and again.
    const uint32_t pitch = size.width * bytes, fit = SPACE / pitch;
    const uint32_t rows = !fit ? 1 : fit < size.height ? fit : size.height;
    Upload *u;
    CHECK(material(g));
    CHECK(upload_space(g, (size_t)rows * pitch, 16, &u));
    uint8_t *out = (uint8_t *)u->staging.mapped + u->cursor, block[4096];
    for (size_t at = 0; at < sizeof(block); at += bytes)
        memcpy(block + at, texel, bytes);
    for (size_t at = 0, all = (size_t)rows * pitch; at < all; at += sizeof(block))
        memcpy(out + at, block, all - at < sizeof(block) ? all - at : sizeof(block));
    VkBufferImageCopy copies[COPIES];
    uint32_t n = 0;
    for (uint32_t z = 0; z < size.depth; ++z)
        for (uint32_t y = 0; y < size.height; y += rows) {
            const uint32_t left = size.height - y;
            copies[n++] = (VkBufferImageCopy){
                .bufferOffset = u->cursor, .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, layer, 1},
                .imageOffset = {0, (int32_t)y, (int32_t)z}, .imageExtent = {size.width, left < rows ? left : rows, 1}};
            if (n < COPIES && (left > rows || z + 1 < size.depth))
                continue;
            vkCmdCopyBufferToImage(g->cmd, u->staging.buffer, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, n, copies);
            n = 0;
        }
    u->cursor += (size_t)rows * pitch;
    return VK_SUCCESS;
}

// Clears a mip of one layer. An image has `several` formats if its views may.
static void clear_image(Gpu *g, VkImage image, VkFormat format, int several, uint32_t mip, uint32_t layer,
                        VkExtent3D size, const VkClearColorValue *color) {
    uint32_t texel[4];
    const uint32_t bytes = several ? lost_texel(g, format, color, texel) : 0;
    if (bytes && fill_image(g, image, mip, layer, size, texel, bytes) == VK_SUCCESS)
        return;
    const VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, mip, 1, layer, 1};
    vkCmdClearColorImage(g->cmd, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, color, 1, &range);
}

static int several_formats12(const Surface12 *s) { return surface_formats12[s->format12].primary != s->format12; }

static void clear_level12(Gpu *g, const Surface12 *s, uint32_t mip, const VkClearColorValue *color) {
    const VkExtent3D size = {mip_size(s->extent.width, mip), mip_size(s->extent.height, mip),
                             mip_size(s->extent.depth, mip)};
    // No copy reaches an image with samples, see black_surface_clear12.
    clear_image(g, s->target.image, s->format, several_formats12(s) && s->samples == VK_SAMPLE_COUNT_1_BIT, mip,
                s->target.slice, size, color);
}

// Without a surface, it is the image of the window.
static void clear_color(Gpu *g, const Target *target, const Surface12 *s, const VkClearColorValue *color) {
    if (s)
        clear_level12(g, s, 0, color);
    else
        clear_image(g, target->image, g->target_format, 0, 0, 0, g->extent, color);
}
