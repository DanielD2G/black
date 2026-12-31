#pragma once
#ifdef __linux__
#include "twin12.h"
#endif

// Buffers keep their own VkBuffer and local offsets. Only the memory binding
// and the CPU mapping refer to a subrange of the allocation.
typedef struct Pool12 {
    struct Pool12 *next, **prev;
    Heap12 *high;
    VkDeviceMemory memory;
    void *mapped;
    VkDeviceSize size, available;
    uint32_t type, heap, priority;
    // The view alignment while the guest range maps this memory.
    uint32_t placed;
    uint64_t guest; // the range of a parked or shared block
    int shared;     // small uploads take pieces of it
#ifdef __linux__
    TwinCheck12 check;
#endif
    void *twin;     // what the driver leaves mapped after it frees the memory
} Pool12;

enum { NORMAL_PRIORITY12 = 0x78000000 };

// Preserve the fine-grained 16-bit subranking above HIGH, as in vkd3d-proton.
// The Vulkan default is 0.5 and zero is reserved for eviction.
static float memory_priority12(uint32_t n) {
    const uint32_t high = 0xa0010000u, last = high + 65535;
    if (n <= NORMAL_PRIORITY12)
        return 0.001f + 0.499f * (n / (float)NORMAL_PRIORITY12);
    if (n <= high)
        return 0.5f + 0.2f * ((n - NORMAL_PRIORITY12) / (float)(high - NORMAL_PRIORITY12));
    if (n <= last)
        return 0.7f + 0.1f * ((n - high) / 65535.0f);
    return 0.8f + 0.2f * ((n - last) / (float)(UINT32_MAX - last));
}

// A pool shares one VkDeviceMemory. Never demote another live suballocation.
static void update_priority12(Gpu *g, Pool12 *p, uint32_t old, uint32_t next) {
    if (!g->set_priority12 || p->mapped)
        return;
    if (next < p->priority && old == p->priority) {
        for (const Heap12 *h = p->high; h; h = h->lower)
            if (h->priority > next)
                next = h->priority;
    } else if (next <= p->priority) {
        return;
    }
    if (next != p->priority) {
        g->set_priority12(g->device, p->memory, memory_priority12(next));
        p->priority = next;
    }
}

void black_priority12(Gpu *g, Heap12 *h, Surface12 *s, uint32_t priority) {
    if (!g || !g->set_priority12)
        return;
    if (s && s->placed)
        g->set_priority12(g->device, s->placed->memory, memory_priority12(priority));
    else if (s && s->target.texture)
        g->set_priority12(g->device, s->target.texture, memory_priority12(priority));
    if (h && h->pool && h->priority != priority) {
        uint32_t old = h->priority;
        h->priority = priority;
        update_priority12(g, h->pool, old, priority);
    }
}

uint64_t black_heap_limit12(const Gpu *g) {
    VkDeviceSize limit = g ? g->adapter->max_allocation_size : 0;
    if (!limit)
        limit = 256ull << 20;
    // Input assembly offsets are 32-bit. A placed heap can span many buffers.
    return (limit < UINT32_MAX ? limit : UINT32_MAX) & ~65535ull;
}

static int free_placed12(Gpu *g, Pool12 *p);
static void close_twin12(void *twin, size_t bytes);

static void free_pool12(Gpu *g, Pool12 *p) {
    if (p->mapped && !p->placed)
        vkUnmapMemory(g->device, p->memory);
    free_device_memory(g, p->memory);
    close_twin12(p->twin, p->size);
    account_memory12(g->adapter, p->heap, -(int64_t)p->size);
    g->pool_bytes12 -= p->size;
    --g->pool_count12;
    free(p);
}

static void free_storage12(Gpu *g, Heap12 *h) {
    expire12(g, (uint64_t)h->storage.buffer);
    vkDestroyBuffer(g->device, h->storage.buffer, NULL);
    Pool12 *p = h->pool;
    if (!p)
        return;
    p->available += h->end - h->offset;
    if (h->lower)
        h->lower->higher = h->higher;
    if (h->higher)
        h->higher->lower = h->lower;
    else
        p->high = h->lower;
    if (p->high) {
        update_priority12(g, p, h->priority, 0);
        return;
    }
    *p->prev = p->next;
    if (p->next)
        p->next->prev = p->prev;
    if (p->guest) {
        Pool12 **last = &g->parked12;
        while (*last)
            last = &(*last)->next;
        p->next = NULL;
        *last = p;
        if (p->shared) {
            p->shared = 0;
            g->parked_bytes12 += p->size;
        }
        return;
    }
    if (p->placed)
        free_placed12(g, p);
    else
        free_pool12(g, p);
}

// A small mapped buffer can pin a large upload pool long after a burst of
// transfers. Give small buffers their own pools. Larger transfers still
// benefit from reusing a full block as the requested size grows.
static VkDeviceSize pool_size12(VkDeviceSize limit, VkDeviceSize bytes, int mapped) {
    VkDeviceSize size = 32u << 20;
    if (mapped)
        size = bytes <= (8u << 20) ? 16u << 20 : 64u << 20;
    return size < limit ? size : limit;
}

static int new_pool12(Gpu *g, Heap12 *h, VkMemoryRequirements req, int mapped,
                      int dedicated, VkDeviceSize size, Pool12 **out) {
    VkPhysicalDeviceMemoryProperties props;
    vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
    VkMemoryPropertyFlags flags = mapped ?
        VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT :
        VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    if (dedicated || req.size >= size / 2)
        size = req.size;
    VkMemoryDedicatedAllocateInfo only = {.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,
                                           .buffer = h->storage.buffer};
    Pool12 *p = calloc(1, sizeof(*p));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkResult result = VK_ERROR_FEATURE_NOT_PRESENT;
    for (uint32_t i = 0; i < props.memoryTypeCount; ++i) {
        if (!(req.memoryTypeBits & (1u << i)) || (props.memoryTypes[i].propertyFlags & flags) != flags)
            continue;
        uint32_t heap = props.memoryTypes[i].heapIndex;
        VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
            .pNext = dedicated ? &only : NULL, .memoryTypeIndex = i, .allocationSize = size};
        // Keep small buffers usable when the full block exceeds the remaining
        // budget or the host cannot map it contiguously.
        for (;;) {
            result = allocate_device_memory(g, &info, &p->memory);
            if (!result && mapped) {
                result = vkMapMemory(g->device, p->memory, 0, VK_WHOLE_SIZE, 0, &p->mapped);
                if (result)
                    free_device_memory(g, p->memory);
            }
            if (!result) {
                p->heap = heap;
                p->type = i;
                p->priority = NORMAL_PRIORITY12;
                p->size = p->available = info.allocationSize;
                p->prev = &g->pool12;
                p->next = g->pool12;
                if (p->next)
                    p->next->prev = &p->next;
                g->pool12 = p;
                account_memory12(g->adapter, heap, p->size);
                g->pool_bytes12 += p->size;
                ++g->pool_count12;
                *out = p;
                return VK_SUCCESS;
            }
            if (result == VK_ERROR_DEVICE_LOST || result == VK_ERROR_TOO_MANY_OBJECTS) {
                free(p);
                return result;
            }
            if (info.allocationSize == req.size)
                break;
            info.allocationSize = req.size;
        }
    }
    free(p);
    return result;
}

// Walk ranges in descending address order. Appending to the high end is
// constant time, and releasing a range merges neighbouring gaps implicitly.
static int reserve_range12(Pool12 *p, Heap12 *h, VkMemoryRequirements req) {
    if (p->available < req.size)
        return 0;
    VkDeviceSize end = p->size;
    Heap12 *higher = NULL;
    for (Heap12 *lower = p->high;; lower = lower->lower) {
        VkDeviceSize at = lower ? lower->end : 0;
        at = (at + req.alignment - 1) & ~(req.alignment - 1);
        if (at <= end && req.size <= end - at) {
            p->available -= req.size;
            h->offset = at;
            h->end = at + req.size;
            h->pool = p;
            h->higher = higher;
            h->lower = lower;
            if (lower)
                lower->higher = h;
            if (higher)
                higher->lower = h;
            else
                p->high = h;
            return 1;
        }
        if (!lower)
            return 0;
        higher = lower;
        end = lower->offset;
    }
}

// A transfer can also fit in a smaller mapped pool. Keep the restriction
// in the other direction so a small upload cannot pin a larger block.
// At the allocation limit (size == 0), try every compatible gap.
static int reuse_pool12(Gpu *g, Heap12 *h, VkMemoryRequirements req, int mapped, VkDeviceSize size) {
    for (Pool12 *p = g->pool12; p; p = p->next)
        if ((!size || p->size == size || (mapped && p->size < size)) &&
            !!p->mapped == mapped && !p->placed &&
            (req.memoryTypeBits & (1u << p->type)) && reserve_range12(p, h, req))
            return 1;
    return 0;
}

static int submission_status(Gpu *g, int wait);

static int bind_pool12(Gpu *g, Heap12 *h, int mapped) {
    VkMemoryDedicatedRequirements dedicated = {.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_REQUIREMENTS};
    VkMemoryRequirements req;
    if (g->requirements2) {
        VkBufferMemoryRequirementsInfo2 info = {.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_REQUIREMENTS_INFO_2,
                                                .buffer = h->storage.buffer};
        VkMemoryRequirements2 out = {.sType = VK_STRUCTURE_TYPE_MEMORY_REQUIREMENTS_2, .pNext = &dedicated};
        vkGetBufferMemoryRequirements2(g->device, &info, &out);
        req = out.memoryRequirements;
    } else {
        vkGetBufferMemoryRequirements(g->device, h->storage.buffer, &req);
    }
    const VkDeviceSize limit = black_heap_limit12(g);
    if (req.size > limit)
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    // Poll without resetting the submission fence or publishing the frame.
    if (g->retired_heaps12 && g->pending && submission_status(g, 0) == VK_SUCCESS)
        collect_heaps12(g, 0);
    const VkDeviceSize size = pool_size12(limit, req.size, mapped);
    const int only = dedicated.requiresDedicatedAllocation;
    if (only || !reuse_pool12(g, h, req, mapped, size)) {
        Pool12 *p;
        int rc = new_pool12(g, h, req, mapped, only, size, &p);
        if (rc == VK_SUCCESS) {
            reserve_range12(p, h, req);
        } else if (only || rc == VK_ERROR_DEVICE_LOST || !reuse_pool12(g, h, req, mapped, 0)) {
            // All allowed types, smaller allocations and gaps were tried.
            if (!recover_memory(g, rc, req.size, 0))
                return rc;
            CHECK(new_pool12(g, h, req, mapped, only, req.size, &p));
            reserve_range12(p, h, req);
        }
    }
    Pool12 *p = h->pool;
    h->priority = NORMAL_PRIORITY12;
    update_priority12(g, p, 0, h->priority);
    CHECK(vkBindBufferMemory(g->device, h->storage.buffer, p->memory, h->offset));
    h->storage.memory = p->memory;
    if (mapped)
        h->storage.mapped = (uint8_t *)p->mapped + h->offset;
    return VK_SUCCESS;
}
