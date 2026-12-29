#pragma once

typedef struct {
    VkOffset3D src, dst;
    VkExtent3D size;
} Box12;

static int whole_region12(VkExtent3D size, VkExtent3D base, uint32_t mip) {
    return size.width == mip_size(base.width, mip) && size.height == mip_size(base.height, mip) &&
           size.depth == mip_size(base.depth, mip);
}

// Preserve texels outside the box, including untouched portions of a newly allocated mip.
static int region_access12(Gpu *g, Surface12 *s, uint32_t sub, int write,
                           VkImageSubresourceLayers *layers) {
    VkImageAspectFlags aspect = VK_IMAGE_ASPECT_COLOR_BIT;
    if (s)
        plane12(s, &sub, &aspect);
    if (s && (sub >= s->target.levels * s->layers || !s->target.image ||
              (aspect == VK_IMAGE_ASPECT_STENCIL_BIT && !depth_bytes12(s, 1))))
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t mip = s ? sub % s->target.levels : 0, layer = s ? sub / s->target.levels : 0;
    if (s && undefined_part12(s, mip, layer))
        CHECK(initialize_mips12(g, s, 1u << mip, layer));
    CHECK(prepare_transfer12(g, s, layer, mip, write ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL :
                                                     VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 0));
    *layers = (VkImageSubresourceLayers){aspect, mip, layer + (s ? s->target.slice : 0), 1};
    if (s)
        s->batch = g->batch;
    return VK_SUCCESS;
}

int black_copy_box12(Gpu *g, Surface12 *dst, uint32_t to, Surface12 *src, uint32_t from, const Box12 *box) {
    if (!g || !src || !dst || (src == dst && from == to) || !box || src->samples != dst->samples)
        return VK_ERROR_INITIALIZATION_FAILED;
    // Vulkan only copies a plane to the same plane of another image.
    const int depth = depth_image12(src) || depth_image12(dst);
    if (depth && (src->format != dst->format || (from >= src->target.levels * src->layers) !=
                                                    (to >= dst->target.levels * dst->layers)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (src->bc || dst->bc) {
        if (!src->bc || !dst->bc || surface_formats12[src->format12].bytes != surface_formats12[dst->format12].bytes)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        uint8_t *raw;
        size_t pitch, slice;
        CHECK(bc_bytes12(src, from, box->src, box->size, &raw, &pitch, &slice));
        VkImageSubresourceLayers range;
        CHECK(region_access12(g, dst, to, 1, &range));
        return upload_bc12(g, dst, to, box->dst, box->size, raw, pitch, slice);
    }
    VkImageCopy copy = {.srcOffset = box->src, .dstOffset = box->dst, .extent = box->size};
    CHECK(region_access12(g, src, from, 0, &copy.srcSubresource));
    CHECK(region_access12(g, dst, to, 1, &copy.dstSubresource));
    if (whole_region12(box->size, src->extent, copy.srcSubresource.mipLevel) ||
        whole_region12(box->size, dst->extent, copy.dstSubresource.mipLevel))
        ++g->stats.frame.full_copies;
    VkImageLayout layouts[2];
    CHECK(shared_copy12(g, dst, src, layouts));
    vkCmdCopyImage(g->cmd, src->target.image, layouts[0], dst->target.image, layouts[1], 1, &copy);
    return VK_SUCCESS;
}

int black_transfer_box12(Gpu *g, Surface12 *s, uint32_t sub, Heap12 *h, uint64_t start, uint32_t pitch,
                         uint32_t rows, const Box12 *box, int write, const uint8_t *upload) {
    if (!g || !h || h->retired || !box || (!s && !g->current->image) ||
        (s && s->samples != VK_SAMPLE_COUNT_1_BIT))
        return VK_ERROR_INITIALIZATION_FAILED;
    TexelBlock block = {4, 1};
    if (s) {
        uint32_t index = sub;
        VkImageAspectFlags aspect;
        block = plane12(s, &index, &aspect);
        // A device without this format keeps its depths as floats, which no program expects.
        if (aspect == VK_IMAGE_ASPECT_DEPTH_BIT && s->format12 >= 44 && s->format12 <= 47 &&
            s->format != VK_FORMAT_D24_UNORM_S8_UINT)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (!block.bytes || !block.dim || start % block.bytes || pitch % block.bytes ||
        (h->kind == UPLOAD12 && (!write || !upload)) || (h->kind == READBACK12 && write))
        return VK_ERROR_INITIALIZATION_FAILED;
    uint64_t slice = (uint64_t)rows * pitch;
    uint32_t lines = blocks(box->size.height, block.dim);
    size_t width = blocks(box->size.width, block.dim) * block.bytes;
    if (!lines || !box->size.depth || !width || width > pitch || lines > rows || start > h->storage.size ||
        (uint64_t)(lines - 1) * pitch + width + (box->size.depth - 1) * slice > h->storage.size - start)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkBufferImageCopy copy = {.bufferOffset = start, .bufferRowLength = pitch / block.bytes * block.dim,
                              .bufferImageHeight = rows * block.dim, .imageExtent = box->size,
                              .imageOffset = write ? box->dst : box->src};
    CHECK(region_access12(g, s, sub, write, &copy.imageSubresource));
    if (s && s->bc) {
        if (!write)
            return read_bc12(g, s, sub, box->src, box->size, h, start, pitch, rows);
        if (!upload)
            return buffer_bc12(g, s, sub, box->dst, box->size, h, start, pitch, rows);
        return upload_bc12(g, s, sub, box->dst, box->size, upload, pitch, slice);
    }
    VkImage image = s ? s->target.image : g->current->image;
    if (write) {
        if (upload) {
            g->stats.frame.upload_bytes += width * lines * box->size.depth;
            uint8_t *dst = (uint8_t *)h->storage.mapped + start;
            for (uint32_t z = 0; dst != upload && z < box->size.depth; ++z)
                for (uint32_t y = 0; y < lines; ++y) {
                    size_t offset = z * slice + (size_t)y * pitch;
                    memcpy(dst + offset, upload + offset, width);
                }
        }
        access12(g, h, VK_ACCESS_TRANSFER_READ_BIT);
        vkCmdCopyBufferToImage(g->cmd, h->storage.buffer, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
    } else {
        access12(g, h, VK_ACCESS_TRANSFER_WRITE_BIT);
        if (whole_region12(box->size, s ? s->extent : g->extent, copy.imageSubresource.mipLevel))
            ++g->stats.frame.full_copies;
        vkCmdCopyImageToBuffer(g->cmd, image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, h->storage.buffer, 1, &copy);
    }
    return VK_SUCCESS;
}
