#pragma once

static VkDeviceMemory image_memory12(const Surface12 *s) {
    return s->placed ? s->placed->memory : s->block ? s->block->memory : s->target.texture;
}

static void free_image_heap12(Gpu *g, ImageHeap12 *h) {
    if (g->place12.heap == h)
        g->place12.heap = NULL;
    *h->prev = h->next;
    if (h->next)
        h->next->prev = h->prev;
    if (h->memory)
        account_memory12(g->adapter, h->heap, -(int64_t)h->size);
    free_device_memory(g, h->memory);
    free(h->occupants);
    free(h);
}

void black_image_heap_release12(Gpu *g, ImageHeap12 *h) {
    if (h && !--h->refs)
        free_image_heap12(g, h);
}

// Chooses the place of the next image. A null heap returns to private memory.
int black_image_place12(Gpu *g, ImageHeap12 **heap, uint64_t size, uint64_t offset, uint64_t limit) {
    g->place12.heap = NULL;
    if (!heap)
        return VK_SUCCESS;
    if (!*heap) {
        ImageHeap12 *h = calloc(1, sizeof(*h));
        if (!h)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        h->size = size;
        h->refs = 1;
        h->prev = &g->image_heaps12;
        h->next = g->image_heaps12;
        if (h->next)
            h->next->prev = &h->next;
        g->image_heaps12 = *heap = h;
    }
    g->place12.heap = *heap;
    g->place12.offset = offset;
    g->place12.limit = limit;
    return VK_SUCCESS;
}

static int share_bytes12(const Surface12 *a, const Surface12 *b) {
    return a->target.image != b->target.image && a->block_offset < b->block_offset + b->placed_size &&
           b->block_offset < a->block_offset + a->placed_size;
}

// An image that never held its memory. Preparing it would destroy the texels
// of the owner, and no shader may read it before the guest hands it over.
static int vacant12(const Surface12 *s) {
    if (!s->inactive || s->claimed || s->target.layout != VK_IMAGE_LAYOUT_UNDEFINED)
        return 0;
    for (uint32_t i = 0; (s->layers > 1 || depth_parts12(s)) && i < s->layers * s->target.levels; ++i)
        if (s->layouts[i] != VK_IMAGE_LAYOUT_UNDEFINED)
            return 0;
    return 1;
}

// A placed heap can contain thousands of textures. Count all images,
// including inactive aliases, so that ownership changes need no updates.
// A saturated count stays saturated. A possible overlap always goes
// through the exact byte and image handle checks.
static int count_image12(const Surface12 *s, int change) {
    uint8_t *counts = s->placed->occupants;
    if (!counts)
        return 1;
    const VkDeviceSize last = (s->block_offset + s->placed_size - 1) >> 12;
    int shared = 0;
    for (VkDeviceSize i = s->block_offset >> 12; i <= last; ++i) {
        if (change && counts[i] != UINT8_MAX)
            counts[i] += change;
        shared |= counts[i] > 1;
    }
    return shared;
}

static void join_heap12(ImageHeap12 *h, Surface12 *s, VkDeviceSize size) {
    if (!h)
        return;
    ++h->refs;
    s->placed = h;
    s->placed_size = size;
    if (h->refs == 64 && !h->occupants && h->size <= (256u << 20)) {
        h->occupants = calloc((h->size + 4095) >> 12, 1);
        if (h->occupants)
            for (const Surface12 *o = h->images; o; o = o->beside)
                count_image12(o, 1);
    }
    if (count_image12(s, 1))
        for (const Surface12 *o = h->images; o; o = o->beside)
            if (!o->inactive && share_bytes12(s, o)) {
                s->inactive = 1;
                break;
            }
    s->beside_prev = &h->images;
    s->beside = h->images;
    if (s->beside)
        s->beside->beside_prev = &s->beside;
    h->images = s;
}

static void leave_heap12(Gpu *g, Surface12 *s) {
    if (!s->placed)
        return;
    count_image12(s, -1);
    *s->beside_prev = s->beside;
    if (s->beside)
        s->beside->beside_prev = s->beside_prev;
    black_image_heap_release12(g, s->placed);
    s->placed = NULL;
}

// Returns zero when the image needs memory of its own: the driver can ask for
// more than the guest set aside for it.
static int enter_heap12(Gpu *g, VkMemoryRequirements req, Surface12 *s) {
    ImageHeap12 *h = g->place12.heap;
    const VkDeviceSize offset = g->place12.offset, limit = g->place12.limit;
    g->place12.heap = NULL;
    if (!h || !req.size || req.size > limit || offset % req.alignment ||
        offset > h->size || req.size > h->size - offset)
        return 0;
    if (!h->memory) {
        VkPhysicalDeviceMemoryProperties props;
        vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
        uint32_t type = 0;
        while (type < props.memoryTypeCount &&
               (!(req.memoryTypeBits & (1u << type)) ||
                !(props.memoryTypes[type].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)))
            ++type;
        VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                     .allocationSize = h->size, .memoryTypeIndex = type};
        if (type == props.memoryTypeCount || allocate_device_memory(g, &info, &h->memory))
            return 0;
        h->type = type;
        h->heap = props.memoryTypes[type].heapIndex;
        account_memory12(g->adapter, h->heap, h->size);
    } else if (!(req.memoryTypeBits & (1u << h->type))) {
        return 0;
    }
    s->block_offset = offset;
    join_heap12(h, s, req.size);
    return 1;
}
