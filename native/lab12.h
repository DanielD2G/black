#pragma once

uint8_t *black_lab_readback12(Heap12 *h, uint64_t offset, size_t len) {
    if (!h || h->retired || h->kind != READBACK12 || !h->storage.mapped || !len ||
        offset > h->storage.size || len > h->storage.size - offset)
        return NULL;
    return (uint8_t *)h->storage.mapped + offset;
}

int black_lab_download12(Gpu *g, Surface12 *s, Heap12 *h, uint64_t offset, uint32_t pitch, uint32_t mip) {
    if (s && s->type == VK_IMAGE_TYPE_2D && s->layers == 1 && s->target.levels > 1 &&
        float_mips12(s->format12) && (s->usage & VK_IMAGE_USAGE_STORAGE_BIT))
        return black_surface_mip12(g, s, h, offset, pitch, NULL, mip);
    if (mip)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (s && ((s->type != VK_IMAGE_TYPE_2D && s->type != VK_IMAGE_TYPE_3D) ||
              s->layers != 1 || s->target.levels != 1 || s->samples != VK_SAMPLE_COUNT_1_BIT ||
              ((s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) && s->format12 != 40)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    return black_surface_texture12(g, s, h, offset, pitch, NULL);
}

int black_lab_geometry12(Gpu *g, uint32_t id, uint32_t capacity, const uint8_t *src,
                         uint32_t offset, uint32_t size) {
    int fresh = !geometry_buffer(g, id);
    CHECK(black_gpu_upload_geometry(g, id, capacity, src, offset, size));
    if (fresh && size != capacity) {
        uint8_t *dst = geometry_buffer(g, id)->page->storage.mapped;
        memset(dst, 0, offset);
        memset(dst + offset + size, 0, capacity - offset - size);
    }
    return VK_SUCCESS;
}

int black_lab_texture12(Gpu *g, Surface12 *s, Heap12 *h, size_t base, size_t offset,
                        const void *data, size_t len, uint32_t y, uint32_t rows) {
    if (!g || g->pending || !s || s->samples != VK_SAMPLE_COUNT_1_BIT ||
        s->layers != 1 || !s->target.levels || s->target.levels > MAX_MIPS12 ||
        (s->target.levels > 1 && s->type != VK_IMAGE_TYPE_2D) ||
        ((s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) && s->format12 != 40) ||
        !h || h->kind != UPLOAD12 || h->retired || base > h->storage.size || !data || !len)
        return VK_ERROR_INITIALIZATION_FAILED;
    int depth = s->format12 == 40;
    TexelBlock block = depth ? (TexelBlock){4, 1} : surface_block12(s->format12);
    if (!block.bytes)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkExtent3D extent = s->extent;
    if (rows) {
        if (depth || block.dim != 1 || s->type != VK_IMAGE_TYPE_2D || s->target.levels != 1 ||
            rows >= extent.height || y > extent.height - rows || s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
            return VK_ERROR_INITIALIZATION_FAILED;
        extent.height = rows;
    } else if (y) {
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    size_t size = (size_t)blocks(extent.width, block.dim) * blocks(extent.height, block.dim)
                  * s->extent.depth * block.bytes;
    VkBufferImageCopy copies[MAX_MIPS12];
    for (uint32_t mip = 1; mip < s->target.levels; ++mip) {
        uint32_t width = mip_size(s->extent.width, mip), height = mip_size(s->extent.height, mip);
        size = (size + 3) & ~(size_t)3;
        copies[mip] = (VkBufferImageCopy){.bufferOffset = base + size,
                                         .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, 0, 1},
                                         .imageExtent = {width, height, 1}};
        size += (size_t)blocks(width, block.dim) * blocks(height, block.dim) * block.bytes;
    }
    if (base % (block.bytes < 4 ? 4 : block.bytes) || size > h->storage.size - base ||
        offset >= size || len > size - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    g->stats.frame.upload_bytes += len;
    memcpy((uint8_t *)h->storage.mapped + base + offset, data, len);
    if (offset + len < size)
        return VK_SUCCESS;
    if (depth)
        CHECK(prepare_transfer12(g, s, 0, 0, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0));
    else
        CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    access12(g, h, VK_ACCESS_TRANSFER_READ_BIT);
    copies[0] = (VkBufferImageCopy){.bufferOffset = base,
                                   .imageSubresource = {depth ? VK_IMAGE_ASPECT_DEPTH_BIT : VK_IMAGE_ASPECT_COLOR_BIT,
                                                        0, 0, 1},
                                   .imageOffset = {0, (int32_t)y, 0},
                                   .imageExtent = extent};
    vkCmdCopyBufferToImage(g->cmd, h->storage.buffer, s->target.image, s->target.layout,
                           s->target.levels, copies);
    s->missing_mips = 0;
    s->batch = g->batch;
    return VK_SUCCESS;
}
