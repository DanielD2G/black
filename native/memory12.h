#pragma once

enum { DEFAULT12 = 1, UPLOAD12 = 2, READBACK12 = 3 };

typedef struct Heap12 {
    HostBuffer storage;
    struct Heap12 *next;
#ifdef BLACK_SSBO_DXIL
    Gpu *owner;
#endif
    int kind, initialize, retired;
    VkAccessFlags access;
} Heap12;

static void collect_heaps12(Gpu *g, int all) {
    for (Heap12 **p = &g->heaps12; *p;) {
        Heap12 *h = *p;
        if (all || h->retired) {
            *p = h->next;
            free_host_buffer(g->device, &h->storage);
            free(h);
        } else {
            p = &h->next;
        }
    }
    g->retired12 = 0;
}

void black_heap_release12(Gpu *g, Heap12 *h) {
    h->retired = g->retired12 = 1;
    if (!g->pending && !g->recording)
        collect_heaps12(g, 0);
}

static int storage12(Gpu *g, HostBuffer *b, int type, VkDeviceSize size) {
    VkBufferUsageFlags usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    if (type != READBACK12)
        usage |= VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT |
                 VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT |
                 VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT;
    VkBufferCreateInfo buffer = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
                                 .size = size, .usage = usage};
    CHECK(vkCreateBuffer(g->device, &buffer, NULL, &b->buffer));
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(g->device, b->buffer, &req);
    VkMemoryPropertyFlags flags = type == DEFAULT12 ? VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT :
        VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    CHECK(allocate(g, req, flags, &b->memory));
    CHECK(vkBindBufferMemory(g->device, b->buffer, b->memory, 0));
    b->size = size;
    if (type != DEFAULT12)
        CHECK(vkMapMemory(g->device, b->memory, 0, VK_WHOLE_SIZE, 0, &b->mapped));
    return VK_SUCCESS;
}

int black_heap_create12(Gpu *g, uint32_t kind, uint64_t size, int zero, Heap12 **out) {
    if (kind < DEFAULT12 || kind > READBACK12 || !size || size % 65536)
        return VK_ERROR_INITIALIZATION_FAILED;
    Heap12 *h = calloc(1, sizeof(*h));
    if (!h)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int result = storage12(g, &h->storage, kind, size);
    if (result) {
        free_host_buffer(g->device, &h->storage);
        free(h);
        return result;
    }
#ifdef BLACK_SSBO_DXIL
    h->owner = g;
#endif
    h->kind = kind;
    h->initialize = zero && kind == DEFAULT12;
    if (kind == READBACK12)
        memset(h->storage.mapped, 0, size);
    h->next = g->heaps12;
    g->heaps12 = h;
    *out = h;
    return VK_SUCCESS;
}

enum {
    IA_READ12 = VK_ACCESS_VERTEX_ATTRIBUTE_READ_BIT | VK_ACCESS_INDEX_READ_BIT,
    UAV_ACCESS12 = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT,
    HEAP_WRITE12 = VK_ACCESS_TRANSFER_WRITE_BIT | VK_ACCESS_SHADER_WRITE_BIT
};

static VkPipelineStageFlags stages12(VkAccessFlags access) {
    return (access & IA_READ12 ? VK_PIPELINE_STAGE_VERTEX_INPUT_BIT : 0) |
           (access & UAV_ACCESS12 ? VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT : 0) |
           (access & (VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT)
                ? VK_PIPELINE_STAGE_TRANSFER_BIT : 0);
}

static void ordered_access12(Gpu *g, Heap12 *h, VkAccessFlags next, VkPipelineStageFlags wait) {
    if (h->initialize) {
        vkCmdFillBuffer(g->cmd, h->storage.buffer, 0, VK_WHOLE_SIZE, 0);
        h->initialize = 0;
        h->access = VK_ACCESS_TRANSFER_WRITE_BIT;
    }
    if (h->access && ((h->access | next) & HEAP_WRITE12)) {
        // Once a write leaves the tracked state, all later readers need visibility.
        VkAccessFlags visible = next;
        if (h->kind == DEFAULT12 && !(next & HEAP_WRITE12)) {
            visible = IA_READ12 | VK_ACCESS_TRANSFER_READ_BIT;
#ifdef BLACK_SSBO_DXIL
            if (g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT)
                visible |= VK_ACCESS_SHADER_READ_BIT;
#endif
        }
        VkBufferMemoryBarrier barrier = {
            .sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
            .srcAccessMask = h->access,
            .dstAccessMask = visible,
            .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
            .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
            .buffer = h->storage.buffer, .size = VK_WHOLE_SIZE};
        vkCmdPipelineBarrier(g->cmd, stages12(h->access) | wait, stages12(visible),
                             0, 0, NULL, 1, &barrier, 0, NULL);
    } else {
        if (wait)
            vkCmdPipelineBarrier(g->cmd, wait, stages12(next), 0, 0, NULL, 0, NULL, 0, NULL);
        next |= h->access;
    }
    h->access = next;
    if (h->kind == READBACK12)
        g->host_write12 = 1;
}

static void access12(Gpu *g, Heap12 *h, VkAccessFlags next) {
    ordered_access12(g, h, next, 0);
}

int black_heap_immediate12(Gpu *g, Heap12 *dst, uint64_t offset, const void *data,
                           uint32_t size, uint32_t mode) {
    if (!dst || dst->retired || dst->kind == UPLOAD12 || !data || !size || size > 65536 ||
        offset % 4 || size % 4 || offset > dst->storage.size || size > dst->storage.size - offset ||
        mode > 2 || (mode && size != 4))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    // Portable transfer writes conservatively retire earlier work for both marker modes.
    ordered_access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT, mode ? VK_PIPELINE_STAGE_ALL_COMMANDS_BIT : 0);
    vkCmdUpdateBuffer(g->cmd, dst->storage.buffer, offset, size, data);
    if (mode == 1)
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                             0, 0, NULL, 0, NULL, 0, NULL);
    return VK_SUCCESS;
}

typedef struct {
    uint32_t start, count, width, min, max;
} Indices12;

int black_heap_input12(Gpu *g, Heap12 *h, uint32_t slot, uint32_t start, uint32_t end,
                       const Indices12 *indices) {
    if (!h || h->retired || h->kind != DEFAULT12 || start >= end || end > h->storage.size ||
        slot > STREAMS || (slot == STREAMS) != (indices != NULL))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    CHECK(begin(g));
    if (h->initialize || (h->access & HEAP_WRITE12))
        end_draw(g);
    access12(g, h, IA_READ12);
    struct Geometry *geo = g->geometry;
    geo->local[slot].begin = start;
    geo->local[slot].page.storage.buffer = h->storage.buffer;
    geo->local[slot].buffer = (GeometryBuffer){&geo->local[slot].page, end, indices ? 2u : 1u, 1, 0};
    if (indices)
        geo->local_indices = (IndexRange){0, indices->start, indices->count, indices->width,
                                          indices->min, indices->max};
    return VK_SUCCESS;
}

int black_heap_copy12(Gpu *g, Heap12 *dst, uint64_t to, Heap12 *src, uint64_t from,
                      uint64_t len, const void *upload) {
    if (!len || dst->kind == UPLOAD12 || src->kind == READBACK12 ||
        from > src->storage.size || len > src->storage.size - from ||
        to > dst->storage.size || len > dst->storage.size - to ||
        (src == dst && from < to + len && to < from + len) ||
        (src->kind == UPLOAD12 && !upload))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    if (src->kind == UPLOAD12)
        memcpy((uint8_t *)src->storage.mapped + from, upload, len);
    if (src == dst) {
        access12(g, src, VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT);
    } else {
        access12(g, src, VK_ACCESS_TRANSFER_READ_BIT);
        if (len == dst->storage.size)
            dst->initialize = 0;
        access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT);
    }
    VkBufferCopy region = {.srcOffset = from, .dstOffset = to, .size = len};
    vkCmdCopyBuffer(g->cmd, src->storage.buffer, dst->storage.buffer, 1, &region);
    return VK_SUCCESS;
}

static int prepare_transfer12(Gpu *g, Surface12 *s, uint32_t layer, uint32_t mip,
                              VkImageLayout layout, int disjoint) {
    if (s && s->format == VK_FORMAT_D32_SFLOAT) {
        CHECK(begin(g));
        end_draw(g);
        transition_depth(g, s->target.image, &s->target.layout, dsv_range12(s), layout);
        return VK_SUCCESS;
    }
    if (!s || s->layers == 1)
        return prepare_image_access(g, s ? &s->target : g->current, layout, disjoint);
    uint8_t *state = &s->layouts[layer * s->target.levels + mip];
    Target selected = {.image = s->target.image, .layout = *state, .levels = 1};
    CHECK(prepare_image_range(g, &selected, layout, disjoint, layer, mip));
    *state = (uint8_t)layout;
    return VK_SUCCESS;
}

static int initialize_mips12(Gpu *g, Surface12 *s, uint32_t missing, uint32_t layer);

static int heap_texture12(Gpu *g, Surface12 *s, uint32_t subresource, TexelBlock block,
                          Heap12 *h, uint64_t offset, uint32_t pitch, const void *upload) {
    Target *target = s ? &s->target : g->current;
    if (!target->image || !h || h->retired)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t layer = 0, mip = subresource;
    VkImageLayout layout = target->layout;
    if (s && s->layers > 1) {
        layer = subresource / s->target.levels;
        mip = subresource % s->target.levels;
        layout = s->layouts[subresource];
    }
    VkExtent3D extent = s ? s->extent : g->extent;
    extent.width = mip_size(extent.width, mip);
    extent.height = mip_size(extent.height, mip);
    VkBufferImageCopy copy;
    CHECK(placed(&h->storage, offset, pitch, extent, block, &copy));
    if (s && s->format == VK_FORMAT_D32_SFLOAT)
        copy.imageSubresource.aspectMask = VK_IMAGE_ASPECT_DEPTH_BIT;
    copy.imageSubresource.mipLevel = mip;
    copy.imageSubresource.baseArrayLayer = layer;
    uint32_t missing = s ? s->missing_mips & (1u << mip) : 0;
    if (h->kind == UPLOAD12 && upload) {
        CHECK(prepare_transfer12(g, s, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, missing != 0));
        copy_rows((uint8_t *)h->storage.mapped + offset, upload, 0, pitch, extent, block);
        access12(g, h, VK_ACCESS_TRANSFER_READ_BIT);
        vkCmdCopyBufferToImage(g->cmd, h->storage.buffer, target->image,
                               VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
        if (missing)
            s->missing_mips &= ~missing;
    } else if (h->kind == READBACK12 && !upload && (s || layout != VK_IMAGE_LAYOUT_UNDEFINED)) {
        if (missing || layout == VK_IMAGE_LAYOUT_UNDEFINED)
            CHECK(initialize_mips12(g, s, 1u << mip, layer));
        CHECK(prepare_transfer12(g, s, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
        access12(g, h, VK_ACCESS_TRANSFER_WRITE_BIT);
        vkCmdCopyImageToBuffer(g->cmd, target->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                               h->storage.buffer, 1, &copy);
    } else {
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    return VK_SUCCESS;
}

int black_heap_texture12(Gpu *g, Heap12 *h, uint64_t offset, uint32_t pitch, const void *upload) {
    return heap_texture12(g, NULL, 0, (TexelBlock){4, 1}, h, offset, pitch, upload);
}

int black_heap_read12(Gpu *g, Heap12 *h, uint64_t offset, void *dst, size_t len) {
    if (!dst || g->pending || h->kind != READBACK12 || offset > h->storage.size ||
        len > h->storage.size - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    memcpy(dst, (const uint8_t *)h->storage.mapped + offset, len);
    return VK_SUCCESS;
}
