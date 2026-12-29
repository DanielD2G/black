#pragma once

// D3D12's 64 KiB tile heap is the durable backing. On a sparse device the
// native resource needs residency only for mapped tiles. A tile keeps its
// allocation across remaps, since sync_tiles12 refreshes its bytes on submit.
typedef struct Sparse12 {
    VkMemoryRequirements req;
    VkExtent3D shape;
    uint32_t count;
    VkDeviceMemory pages[];
} Sparse12;

static Sparse12 *sparse_pages12(VkMemoryRequirements req, uint32_t count, VkExtent3D shape) {
    if (!count || !req.alignment || 65536 % req.alignment)
        return NULL;
    Sparse12 *s = calloc(1, sizeof(*s) + count * sizeof(*s->pages));
    if (s) {
        s->req = req;
        s->req.size = 65536;
        s->count = count;
        s->shape = shape;
    }
    return s;
}

static void free_sparse12(Gpu *g, Sparse12 *s) {
    if (!s)
        return;
    for (uint32_t i = 0; i < s->count; ++i)
        if (s->pages[i])
            free_device_memory(g, s->pages[i]);
    free(s);
}

typedef struct {
    uint32_t index, mapped, sub, x, y, z;
} TileBind12;

static int bind_pages12(Gpu *g, Sparse12 *s, VkBuffer buffer, Surface12 *image,
                        const TileBind12 *changes, uint32_t count) {
    if (!s || !count)
        return VK_SUCCESS;
    VkSparseMemoryBind *buffers = buffer ? calloc(count, sizeof(*buffers)) : NULL;
    VkSparseImageMemoryBind *images = image ? calloc(count, sizeof(*images)) : NULL;
    if (!buffers && !images)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int rc = VK_SUCCESS;
    uint32_t n = 0;
    for (uint32_t i = 0; i < count; ++i) {
        TileBind12 c = changes[i];
        if (c.index >= s->count) {
            rc = VK_ERROR_INITIALIZATION_FAILED;
            break;
        }
        if (!!s->pages[c.index] == !!c.mapped)
            continue;
        VkDeviceMemory memory = VK_NULL_HANDLE;
        if (c.mapped && (rc = allocate(g, s->req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &memory)))
            break;
        if (buffer) {
            buffers[n] = (VkSparseMemoryBind){.resourceOffset = (uint64_t)c.index * 65536,
                                               .size = 65536, .memory = memory};
        } else {
            uint32_t mip = c.sub % image->target.levels;
            VkExtent3D extent = s->shape;
            uint32_t w = mip_size(image->extent.width, mip) - c.x;
            uint32_t h = mip_size(image->extent.height, mip) - c.y;
            uint32_t d = mip_size(image->extent.depth, mip) - c.z;
            if (extent.width > w) extent.width = w;
            if (extent.height > h) extent.height = h;
            if (extent.depth > d) extent.depth = d;
            images[n] = (VkSparseImageMemoryBind){
                .subresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, c.sub / image->target.levels},
                .offset = {(int32_t)c.x, (int32_t)c.y, (int32_t)c.z},
                .extent = extent, .memory = memory};
        }
        ++n;
    }
    if (!rc && n) {
        VkSparseBufferMemoryBindInfo b = {buffer, n, buffers};
        VkSparseImageMemoryBindInfo t = {image ? image->target.image : VK_NULL_HANDLE, n, images};
        VkBindSparseInfo info = {.sType = VK_STRUCTURE_TYPE_BIND_SPARSE_INFO,
            .bufferBindCount = !!buffer, .pBufferBinds = &b,
            .imageBindCount = !!image, .pImageBinds = &t};
        // Sparse binding is not ordered against queue submissions by default.
        settle_driver12(g->driver12, DRAIN_SPARSE12);
        rc = vkQueueWaitIdle(g->queue);
        if (!rc)
            rc = vkQueueBindSparse(g->queue, 1, &info, VK_NULL_HANDLE);
        if (!rc)
            rc = vkQueueWaitIdle(g->queue);
    }
    for (uint32_t i = 0, j = 0; i < count && j < n; ++i) {
        TileBind12 c = changes[i];
        if (!!s->pages[c.index] == !!c.mapped)
            continue;
        VkDeviceMemory memory = buffer ? buffers[j].memory : images[j].memory;
        if (!rc) {
            if (s->pages[c.index])
                free_device_memory(g, s->pages[c.index]);
            s->pages[c.index] = memory;
        } else if (memory) {
            free_device_memory(g, memory);
        }
        ++j;
    }
    free(buffers);
    free(images);
    return rc;
}
