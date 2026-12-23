#pragma once

#define BCDECDEF static inline
#define BCDEC_IMPLEMENTATION
#define BCDEC_BC4BC5_PRECISE
#include "bcdec.h"

// Retain D3D block bytes separately. Sampling uses an uncompressed Vulkan image,
// while copies and readbacks must preserve even the unused bits of each block.
static VkFormat decoded_format12(uint32_t format) {
    switch (format) {
    case 72: case 75: case 78: case 99: return VK_FORMAT_R8G8B8A8_SRGB;
    case 79: case 80: return VK_FORMAT_R8_UNORM;
    case 81: return VK_FORMAT_R8_SNORM;
    case 82: case 83: return VK_FORMAT_R8G8_UNORM;
    case 84: return VK_FORMAT_R8G8_SNORM;
    case 94: case 95: case 96: return VK_FORMAT_R16G16B16A16_SFLOAT;
    default: return VK_FORMAT_R8G8B8A8_UNORM;
    }
}

static uint32_t decoded_bytes12(unsigned family) {
    return family == 79 ? 1 : family == 82 ? 2 : family == 94 ? 8 : 4;
}

static void decode_block12(uint32_t format, const void *src, void *dst) {
    switch (surface_formats12[format].family) {
    case 70: bcdec_bc1(src, dst, 16); break;
    case 73: bcdec_bc2(src, dst, 16); break;
    case 76: bcdec_bc3(src, dst, 16); break;
    case 79: bcdec_bc4(src, dst, 4, format == 81); break;
    case 82: bcdec_bc5(src, dst, 8, format == 84); break;
    case 94: {
        uint16_t half[48], *rgba = dst;
        bcdec_bc6h_half(src, half, 12, format == 96);
        for (int n = 0; n < 16; ++n) {
            memcpy(rgba + n * 4, half + n * 3, 6);
            rgba[n * 4 + 3] = 0x3c00;
        }
        break;
    }
    case 97: bcdec_bc7(src, dst, 16); break;
    }
}

static VkExtent3D bc_extent12(const Surface12 *s, uint32_t sub) {
    uint32_t mip = sub % s->target.levels;
    return (VkExtent3D){mip_size(s->extent.width, mip), mip_size(s->extent.height, mip),
                        mip_size(s->extent.depth, mip)};
}

static int bc_bytes12(Surface12 *s, uint32_t sub, VkOffset3D at, VkExtent3D size,
                      uint8_t **base, size_t *pitch, size_t *slice) {
    if (sub >= s->target.levels * s->layers)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkExtent3D full = bc_extent12(s, sub);
    if ((at.x | at.y) & 3 || (uint32_t)at.x >= full.width || (uint32_t)at.y >= full.height ||
        (uint32_t)at.z >= full.depth || size.width > full.width - at.x ||
        size.height > full.height - at.y || size.depth > full.depth - at.z)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t bytes = surface_formats12[s->format12].bytes;
    *pitch = blocks(full.width, 4) * bytes;
    *slice = *pitch * blocks(full.height, 4);
    if (!s->bc[sub]) {
        s->bc[sub] = calloc(full.depth, *slice);
        if (!s->bc[sub])
            return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    *base = s->bc[sub] + *slice * at.z + *pitch * (at.y / 4) + bytes * (at.x / 4);
    return VK_SUCCESS;
}

static int bc_staging12(Gpu *g, uint32_t kind, size_t bytes, Heap12 **out) {
    if (bytes > SIZE_MAX - 65535)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    return black_heap_create12(g, kind, (bytes + 65535) & ~(size_t)65535, 0, out);
}

static int upload_bc12(Gpu *g, Surface12 *s, uint32_t sub, VkOffset3D at, VkExtent3D size,
                       const uint8_t *src, size_t pitch, size_t slice) {
    uint8_t *raw;
    size_t row, plane;
    CHECK(bc_bytes12(s, sub, at, size, &raw, &row, &plane));
    SurfaceFormat12 f = surface_formats12[s->format12];
    uint32_t bpp = decoded_bytes12(f.family);
    size_t stride = (size_t)size.width * bpp;
    uint32_t layer = sub / s->target.levels, level = sub % s->target.levels;
    CHECK(prepare_transfer12(g, s, layer, level, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0));
    Heap12 *staging;
    CHECK(bc_staging12(g, UPLOAD12, stride * size.height * size.depth, &staging));
    uint8_t *out = staging->storage.mapped;
    for (uint32_t z = 0; z < size.depth; ++z)
        for (uint32_t y = 0; y < size.height; y += 4) {
            uint8_t *line = raw + plane * z + row * (y / 4);
            if (src)
                memmove(line, src + slice * z + pitch * (y / 4), blocks(size.width, 4) * f.bytes);
            for (uint32_t x = 0; x < size.width; x += 4) {
                uint64_t block[16];
                decode_block12(s->format12, line + x / 4 * f.bytes, block);
                uint32_t n = size.width - x < 4 ? size.width - x : 4;
                for (uint32_t j = 0; j < 4 && y + j < size.height; ++j)
                    memcpy(out + (z * size.height + y + j) * stride + x * bpp,
                           (uint8_t *)block + j * 4 * bpp, n * bpp);
            }
        }
    VkBufferImageCopy copy = {.imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, level, layer, 1},
                              .imageOffset = at, .imageExtent = size};
    access12(g, staging, VK_ACCESS_TRANSFER_READ_BIT);
    vkCmdCopyBufferToImage(g->cmd, staging->storage.buffer, s->target.image,
                           VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
    black_heap_release12(g, staging);
    s->batch = g->batch;
    s->missing_mips &= ~(1u << level);
    return VK_SUCCESS;
}

static int read_bc12(Gpu *g, Surface12 *s, uint32_t sub, VkOffset3D at, VkExtent3D size,
                     Heap12 *h, uint64_t offset, uint32_t pitch, uint32_t rows) {
    size_t row, plane;
    uint8_t *raw;
    CHECK(bc_bytes12(s, sub, at, size, &raw, &row, &plane));
    uint32_t width = blocks(size.width, 4) * surface_formats12[s->format12].bytes;
    CHECK(begin(g));
    end_draw(g);
    for (uint32_t z = 0; z < size.depth; ++z)
        for (uint32_t y = 0; y < blocks(size.height, 4); ++y) {
            const uint8_t *p = raw + plane * z + row * y;
            for (uint32_t x = 0; x < width; x += 65536)
                CHECK(black_heap_immediate12(g, h, offset + ((uint64_t)z * rows + y) * pitch + x,
                                             p + x, width - x < 65536 ? width - x : 65536, 0));
        }
    return VK_SUCCESS;
}

// A DEFAULT buffer can have been produced on the GPU earlier in this same list.
// Only this CPU decoding path needs a fence before consuming those bytes.
int black_gpu_submit12(Gpu *g, int target);
int black_gpu_complete(Gpu *g, int wait);

static int buffer_bc12(Gpu *g, Surface12 *s, uint32_t sub, VkOffset3D at, VkExtent3D size,
                       Heap12 *h, uint64_t offset, uint32_t pitch, uint32_t rows) {
    uint64_t slice = (uint64_t)rows * pitch;
    uint32_t width = blocks(size.width, 4) * surface_formats12[s->format12].bytes;
    size_t bytes = (size.depth - 1) * slice + (blocks(size.height, 4) - 1) * (uint64_t)pitch + width;
    if (h->kind != DEFAULT12 || offset > h->storage.size || bytes > h->storage.size - offset ||
        width > pitch || rows < blocks(size.height, 4))
        return VK_ERROR_INITIALIZATION_FAILED;
    Heap12 *readback;
    CHECK(bc_staging12(g, READBACK12, bytes, &readback));
    int rc = black_heap_copy12(g, readback, 0, h, offset, bytes, NULL);
    if (!rc)
        rc = black_gpu_submit12(g, 0);
    if (!rc)
        rc = black_gpu_complete(g, 1);
    if (!rc)
        rc = upload_bc12(g, s, sub, at, size, readback->storage.mapped, pitch, slice);
    black_heap_release12(g, readback);
    return rc;
}
