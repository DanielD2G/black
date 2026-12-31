#pragma once

#ifdef __linux__
#include <fcntl.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <unistd.h>
#endif

// Adreno 840 maps memory at an address of its own before it maps it where the
// program asked, then forgets the first mapping. That one outlives the memory
// and keeps its pages, so the owner of the block has to close it.
#ifdef __linux__
static void close_twin12(void *twin, size_t bytes) {
    if (twin)
        munmap(twin, bytes);
}

// PROCMAP_QUERY of Linux 6.11, which is not in the headers yet. Going through
// the thousands of mappings of a game takes milliseconds instead.
typedef struct {
    uint64_t size, flags, address, start, end, access, page, offset, inode;
    uint32_t major, minor, name_size, id_size;
    uint64_t name, id;
} MapQuery12;

// Whether the mapping at an address is exactly these bytes of the GPU's memory,
// or a negative number if the system does not tell.
static int whole_twin12(const void *at, size_t bytes) {
    static int maps = -2;
    if (maps == -2)
        maps = open("/proc/self/maps", O_RDONLY | O_CLOEXEC);
    char name[64] = "";
    MapQuery12 q = {.size = sizeof(q), .address = (uintptr_t)at, .name = (uintptr_t)name, .name_size = sizeof(name)};
    if (maps < 0 || ioctl(maps, _IOWR('f', 17, MapQuery12), &q))
        return -1;
    return q.start == (uintptr_t)at && q.end - q.start == bytes && strstr(name, "/dev/kgsl");
}

// The address of an ordinary mapping, when it is a whole mapping of the
// process and not a piece of a larger allocation.
static void *find_twin12(Gpu *g, VkDeviceMemory memory, size_t bytes, TwinCheck12 *check) {
    void *at = NULL;
    if (vkMapMemory(g->device, memory, 0, VK_WHOLE_SIZE, 0, &at))
        return NULL;
    int whole = whole_twin12(at, bytes);
    vkUnmapMemory(g->device, memory);
    if (whole >= 0)
        return whole ? at : NULL;
    if (check && at) {
        check->candidate = at;
        check->size = bytes;
        return NULL;
    }
    whole = 0;
    FILE *f = fopen("/proc/self/maps", "re");
    char line[512];
    while (f && !whole && fgets(line, sizeof(line), f)) {
        unsigned long long first, end;
        whole = sscanf(line, "%llx-%llx", &first, &end) == 2 && first == (uintptr_t)at && end - first == bytes &&
                strstr(line, "/dev/kgsl");
    }
    if (f)
        fclose(f);
    return whole ? at : NULL;
}

static int still_mapped12(void *at, size_t bytes) {
    return !msync(at, bytes, MS_ASYNC);
}
#else
static void close_twin12(void *twin, size_t bytes) { (void)twin; (void)bytes; }
#endif

static uint32_t placed_type12(Gpu *g, uint32_t allowed) {
    // Cached and coherent memory only: guest atomics and unaligned accesses need
    // ordinary memory, and the translator reads back root constants from it.
    const VkMemoryPropertyFlags flags = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT |
                                        VK_MEMORY_PROPERTY_HOST_CACHED_BIT;
    VkPhysicalDeviceMemoryProperties props;
    vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
    for (uint32_t i = 0; i < props.memoryTypeCount; ++i)
        if (allowed & (1u << i) && (props.memoryTypes[i].propertyFlags & flags) == flags)
            return i;
    return UINT32_MAX;
}

static int map_placed12(Gpu *g, VkDeviceMemory memory, void *address, void **out) {
    PlacedInfo12 where = {.sType = (VkStructureType)PLACED_INFO12, .address = address};
    MapInfo12 map = {.sType = (VkStructureType)MAP_INFO12, .pNext = &where, .flags = MAP_PLACED_BIT12,
                     .memory = memory, .size = VK_WHOLE_SIZE};
    return ((MapMemory12)g->map_placed12)(g->device, &map, out);
}

// Returns nonzero when another thread took the range before it was reserved.
static int end_placed12(Gpu *g, VkDeviceMemory memory, void *address, size_t size) {
    UnmapInfo12 info = {.sType = (VkStructureType)UNMAP_INFO12, .memory = memory};
    ((UnmapMemory12)g->unmap_placed12)(g->device, &info);
#ifdef __linux__
    const int fixed_noreplace = 0x100000;
    void *back = mmap(address, size, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE | fixed_noreplace, -1, 0);
    if (back == address)
        return 0;
    if (back != MAP_FAILED)
        munmap(back, size);
#else
    (void)address, (void)size;
#endif
    return 1;
}

static int free_placed12(Gpu *g, Pool12 *p) {
#ifdef __linux__
    if (p->check.candidate)
        p->twin = confirmed_twin12(g->checks12, &p->check);
#endif
    int lost = end_placed12(g, p->memory, p->mapped, p->size);
    free_pool12(g, p);
    return lost;
}

// Runs once a device, before the first block: closing a mapping that the
// driver does take care of could close somebody else's.
static int leaves_twin12(Gpu *g) {
#ifdef __linux__
    if (g->twin12)
        return g->twin12 > 0;
    g->twin12 = -1;
    const size_t size = 2 << 20;
    VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                 .memoryTypeIndex = placed_type12(g, UINT32_MAX), .allocationSize = size};
    char *range = mmap(NULL, 2 * size, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
    VkDeviceMemory memory;
    if (range != MAP_FAILED && info.memoryTypeIndex != UINT32_MAX && !allocate_device_memory(g, &info, &memory)) {
        char *at = (char *)(((uintptr_t)range + size - 1) & ~(uintptr_t)(size - 1));
        void *mapped, *twin = find_twin12(g, memory, size, NULL);
        int placed = twin && !map_placed12(g, memory, at, &mapped);
        if (placed)
            end_placed12(g, memory, at, size);
        free_device_memory(g, memory);
        if (placed && still_mapped12(twin, size)) {
            g->twin12 = 1;
            close_twin12(twin, size);
        }
    }
    if (range != MAP_FAILED)
        munmap(range, 2 * size);
    fprintf(stderr, "compat placed uploads leave a second mapping=%d\n", g->twin12 > 0);
    return g->twin12 > 0;
#else
    (void)g;
    return 0;
#endif
}

// Any buffer descriptor may start at a multiple of this.
static uint32_t view_alignment12(const VkPhysicalDeviceLimits *l) {
    VkDeviceSize align = l->minUniformBufferOffsetAlignment;
    if (align < l->minTexelBufferOffsetAlignment)
        align = l->minTexelBufferOffsetAlignment;
    if (align < l->minStorageBufferOffsetAlignment)
        align = l->minStorageBufferOffsetAlignment;
    return align ? (uint32_t)align : 1;
}

static int place_pool12(Gpu *g, Heap12 *h, VkDeviceSize size, void *address) {
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(g->device, h->storage.buffer, &req);
    const uint32_t type = placed_type12(g, req.memoryTypeBits);
    if (req.size > size || type == UINT32_MAX)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    const int twin = leaves_twin12(g);
    Pool12 *p = calloc(1, sizeof(*p));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                 .memoryTypeIndex = type, .allocationSize = size};
    int rc = allocate_device_memory(g, &info, &p->memory);
    if (rc) {
        free(p);
        return rc;
    }
#ifdef __linux__
    if (twin)
        p->twin = find_twin12(g, p->memory, size, &p->check);
#else
    (void)twin;
#endif
#ifdef __linux__
    if (p->check.candidate) {
        uintptr_t a = (uintptr_t)p->check.candidate, b = (uintptr_t)address;
        if ((a < b ? b - a : a - b) < size)
            p->check.candidate = NULL;
        else {
            if (!g->checks12)
                g->checks12 = start_twins12();
            submit_twin12(g->checks12, &p->check);
        }
    }
#endif
    rc = vkBindBufferMemory(g->device, h->storage.buffer, p->memory, 0);
    if (rc) {
#ifdef __linux__
        if (p->check.candidate)
            p->twin = confirmed_twin12(g->checks12, &p->check);
#endif
        free_device_memory(g, p->memory);
        close_twin12(p->twin, size);
        free(p);
        return rc;
    }
    if (map_placed12(g, p->memory, address, &p->mapped)) {
#ifdef __linux__
        if (p->check.candidate)
            p->twin = confirmed_twin12(g->checks12, &p->check);
#endif
        free_device_memory(g, p->memory);
        close_twin12(p->twin, size);
        free(p);
        return VK_ERROR_MEMORY_MAP_FAILED;
    }
    VkPhysicalDeviceMemoryProperties props;
    vkGetPhysicalDeviceMemoryProperties(g->physical, &props);
    p->heap = props.memoryTypes[type].heapIndex;
    p->type = type;
    p->placed = view_alignment12(&g->adapter->limits);
    p->priority = h->priority = NORMAL_PRIORITY12;
    p->size = size;
    p->high = h;
    p->prev = &g->pool12;
    p->next = g->pool12;
    if (p->next)
        p->next->prev = &p->next;
    g->pool12 = p;
    account_memory12(g->adapter, p->heap, p->size);
    g->pool_bytes12 += p->size;
    ++g->pool_count12;
    h->pool = p;
    h->end = size;
    h->storage.memory = p->memory;
    h->storage.mapped = p->mapped;
    return VK_SUCCESS;
}

int black_placed_uploads12(const Gpu *g) {
#ifdef __APPLE__
    if (g && g->try_placed12)
        return 1;
#endif
    return g && g->placed_align12 != 0;
}

static int placed_heap12(const Heap12 *h) {
    return h->pool && h->pool->placed;
}

static int placed_upload12(const Heap12 *h) {
    return h->kind == UPLOAD12 && placed_heap12(h);
}

// Keep identical usage on both sides of a parked allocation. A readback
// needs TRANSFER_DST for copies, query resolves and immediate writes.
static int placed_buffer12(Gpu *g, uint64_t size, VkBuffer *out) {
    VkBufferCreateInfo buffer = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size,
        .usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT |
                 VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT |
                 VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT |
                 VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT |
                 VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT};
    return vkCreateBuffer(g->device, &buffer, NULL, out);
}

static Heap12 *placed_ready12(Gpu *g, Heap12 *h, uint32_t kind) {
#ifdef BLACK_SSBO_DXIL
    h->owner = g;
#endif
    h->kind = kind;
    memset(h->storage.mapped, 0, h->storage.size);
    track_heap12(&g->heaps12, h);
    return h;
}

// The caller owns the range and must end the mapping before reusing it.
// After VK_ERROR_MEMORY_MAP_FAILED the contents of the range are undefined.
int black_host_place12(Gpu *g, uint32_t kind, void *address, uint64_t size, Heap12 **out) {
#ifdef __APPLE__
    if (g->try_placed12)
        fprintf(stderr, "compat placed %s attempt size=%" PRIu64 "\n",
                kind == READBACK12 ? "readback" : "upload", size);
#endif
    if ((kind != UPLOAD12 && kind != READBACK12) || !g->placed_align12 || !size || size % 65536 ||
        size > black_heap_limit12(g) || (uintptr_t)address % g->placed_align12)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    Heap12 *h = calloc(1, sizeof(*h));
    if (!h)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int rc = placed_buffer12(g, size, &h->storage.buffer);
    if (!rc) {
        h->storage.size = size;
        rc = place_pool12(g, h, size, address);
    }
    if (rc) {
        free_storage12(g, h);
        free(h);
        return rc;
    }
    *out = placed_ready12(g, h, kind);
    return VK_SUCCESS;
}

// A program that streams creates an upload heap a frame. A released block keeps
// its memory mapped in the guest range, which the device owns from then on.
enum { PARKED_BYTES12 = 64 << 20 };

int black_upload_park12(Gpu *g, Heap12 *h, uint64_t guest) {
    if (!guest || !h || !placed_heap12(h) || h->retired)
        return 0;
    if (h->pool->shared)
        return 1;
    h->pool->guest = guest;
    g->parked_bytes12 += h->pool->size;
    return 1;
}

static Pool12 *take_parked12(Gpu *g, uint64_t size) {
    Pool12 **at = &g->parked12;
    while (*at && size && (*at)->size != size)
        at = &(*at)->next;
    Pool12 *p = *at;
    if (p) {
        *at = p->next;
        g->parked_bytes12 -= p->size;
    }
    return p;
}

// Shared RAM backs both these mappings and the program's working set.
// When space runs short, keep a smaller reserve for streaming. Check the
// host only while there is something to release, not for every upload.
static Pool12 *excess_parked12(Gpu *g) {
    if (!g->parked12 || g->parked_bytes12 <= (16u << 20))
        return NULL;
    if (g->parked_bytes12 > PARKED_BYTES12)
        return take_parked12(g, 0);
    if (g->frames < g->trim_parked12)
        return NULL;
    if (g->frames >= g->check_parked12) {
        uint64_t total, available;
        black_host_memory(&total, &available);
        g->check_parked12 = g->frames + 32;
        // As for the DXGI budget, leave a sixteenth of RAM free. Use a
        // wider margin for recovery so the reserve does not oscillate.
        if (total && available) {
            if (available < total / 16)
                g->tight_parked12 = 1;
            else if (available >= total / 12)
                g->tight_parked12 = 0;
        }
    }
    if (!g->tight_parked12)
        return NULL;
    // Spread unmapping over frames. The hard cap above still applies.
    g->trim_parked12 = g->frames + 1;
    return take_parked12(g, 0);
}

// Frees the oldest idle block above the limit and returns its guest range, or
// one when that range is no longer the caller's.
uint64_t black_upload_evict12(Gpu *g) {
    Pool12 *p = excess_parked12(g);
    if (!p)
        return 0;
    const uint64_t guest = p->guest;
    return free_placed12(g, p) ? 1 : guest;
}

static void link_pool12(Gpu *g, Pool12 *p) {
    p->prev = &g->pool12;
    p->next = g->pool12;
    if (p->next)
        p->next->prev = &p->next;
    g->pool12 = p;
}

Heap12 *black_host_reuse12(Gpu *g, uint32_t kind, uint64_t size, uint64_t *guest) {
    if (kind != UPLOAD12 && kind != READBACK12)
        return NULL;
    Heap12 *h = g->parked12 ? calloc(1, sizeof(*h)) : NULL;
    Pool12 *p = h ? take_parked12(g, size) : NULL;
    if (!p) {
        free(h);
        return NULL;
    }
    if (placed_buffer12(g, size, &h->storage.buffer) ||
        vkBindBufferMemory(g->device, h->storage.buffer, p->memory, 0)) {
        vkDestroyBuffer(g->device, h->storage.buffer, NULL);
        free(h);
        g->parked_bytes12 += p->size;
        p->next = g->parked12;
        g->parked12 = p;
        return NULL;
    }
    *guest = p->guest;
    p->guest = 0;
    p->available = 0;
    p->high = h;
    link_pool12(g, p);
    h->pool = p;
    h->end = size;
    h->priority = p->priority;
    h->storage.memory = p->memory;
    h->storage.mapped = p->mapped;
    h->storage.size = size;
    return placed_ready12(g, h, kind);
}

// Programs create hundreds of small uploads at once, and mapping each of them
// into the guest costs most of a millisecond. They take pieces of a larger
// block instead, which returns to the parked ones with its last piece.
uint64_t black_upload_shared12(const Gpu *g, uint64_t size) {
    enum { SMALL = 256 << 10, SHARED = 4 << 20 };
    return g->placed_align12 && size && size <= SMALL && size % 4096 == 0 && SHARED <= black_heap_limit12(g) ?
        SHARED : 0;
}

Heap12 *black_host_piece12(Gpu *g, uint32_t kind, uint64_t size, uint64_t *guest) {
    if (kind != UPLOAD12 && kind != READBACK12)
        return NULL;
    const uint64_t shared = black_upload_shared12(g, size);
    Heap12 *h = shared ? calloc(1, sizeof(*h)) : NULL;
    if (!h)
        return NULL;
    VkMemoryRequirements req;
    if (placed_buffer12(g, size, &h->storage.buffer)) {
        free(h);
        return NULL;
    }
    vkGetBufferMemoryRequirements(g->device, h->storage.buffer, &req);
    // Small committed buffers need only their own storage. Preserve the
    // original alignment for full heaps and obey stricter driver limits.
    const VkDeviceSize alignment = size % 65536 ? 4096 : 65536;
    const int fits = req.size <= ((size + 65535) & ~65535ull) && req.alignment <= 65536;
    if (req.size < size)
        req.size = size;
    if (req.alignment < alignment)
        req.alignment = alignment;
    for (Pool12 *p = fits ? g->pool12 : NULL; p && !h->pool; p = p->next)
        if (p->shared && req.memoryTypeBits & (1u << p->type))
            reserve_range12(p, h, req);
    if (fits && !h->pool) {
        Pool12 *p = take_parked12(g, shared);
        if (p) {
            p->shared = 1;
            p->available = p->size;
            p->high = NULL;
            link_pool12(g, p);
            if (req.memoryTypeBits & (1u << p->type))
                reserve_range12(p, h, req);
        }
    }
    Pool12 *p = h->pool;
    if (!p || vkBindBufferMemory(g->device, h->storage.buffer, p->memory, h->offset)) {
        free_storage12(g, h);
        free(h);
        return NULL;
    }
    h->priority = p->priority;
    h->storage.memory = p->memory;
    h->storage.mapped = (uint8_t *)p->mapped + h->offset;
    h->storage.size = size;
    *guest = p->guest + h->offset;
    return placed_ready12(g, h, kind);
}

static size_t free_parked12(Gpu *g, uint64_t *ranges, size_t capacity) {
    size_t n = 0;
    for (Pool12 *p; (p = take_parked12(g, 0));) {
        uint64_t guest = p->guest;
        if (!free_placed12(g, p) && n < capacity)
            ranges[n++] = guest;
    }
#ifdef __linux__
    stop_twins12(g->checks12);
    g->checks12 = NULL;
#endif
    return n;
}

// Whether a descriptor may name the upload heap itself at this offset.
int black_upload_direct12(const Heap12 *h, uint64_t offset, int skew) {
    return h && placed_upload12(h) && !h->retired && (skew || offset % h->pool->placed == 0);
}
