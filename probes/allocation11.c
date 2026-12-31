#ifdef __APPLE__
#define VK_USE_PLATFORM_METAL_EXT
#define VK_ENABLE_BETA_EXTENSIONS
#endif
#include <stdio.h>
#include <vulkan/vulkan.h>
#include <assert.h>

static VkDeviceMemory handles[128];
static VkDeviceSize sizes[128], bytes, ceiling = UINT64_MAX;
static unsigned attempts, heaps, heap, binds;
static int deny_bind, deny_view, deny_sampler;
static uint32_t real_type;
static int mock_host_types, cached_denied, chosen_type;
static VkResult forced;
static void probe_props(VkPhysicalDevice p, VkPhysicalDeviceMemoryProperties *out) {
    vkGetPhysicalDeviceMemoryProperties(p, out);
    if (mock_host_types) {
        VkMemoryPropertyFlags flags = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
        out->memoryTypeCount = 3;
        out->memoryTypes[0] = (VkMemoryType){flags, 0};
        out->memoryTypes[1] = (VkMemoryType){flags | VK_MEMORY_PROPERTY_HOST_CACHED_BIT, 0};
        out->memoryTypes[2] = (VkMemoryType){VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_CACHED_BIT, 0};
    }
    if (heaps) {
        out->memoryHeapCount = heaps;
        out->memoryHeaps[0].size = 11784867840ull;
        out->memoryHeaps[1] = (VkMemoryHeap){4294963200ull, VK_MEMORY_HEAP_DEVICE_LOCAL_BIT};
        out->memoryHeaps[2] = (VkMemoryHeap){14929920ull, VK_MEMORY_HEAP_DEVICE_LOCAL_BIT};
        out->memoryTypeCount = 3;
        for (uint32_t i = 0; i < 3; i++)
            out->memoryTypes[i] = (VkMemoryType){VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, (i + 1) % 3};
    }
}
static void image_req(VkDevice d, VkImage image, VkMemoryRequirements *out) {
    vkGetImageMemoryRequirements(d, image, out);
    if (heaps) {
        assert(out->memoryTypeBits & (1u << real_type));
        out->memoryTypeBits = 1u << ((heap + 2) % 3);
    }
}
static int only_image;
static void image_req2(VkDevice d, const VkImageMemoryRequirementsInfo2 *in, VkMemoryRequirements2 *out) {
    vkGetImageMemoryRequirements2(d, in, out);
    if (heaps)
        image_req(d, in->image, &out->memoryRequirements);
    if (only_image) {
        VkMemoryDedicatedRequirements *dedicated = out->pNext;
        assert(dedicated && dedicated->sType == VK_STRUCTURE_TYPE_MEMORY_DEDICATED_REQUIREMENTS);
        dedicated->requiresDedicatedAllocation = VK_TRUE;
    }
}
static VkResult alloc(VkDevice d, const VkMemoryAllocateInfo *a, const VkAllocationCallbacks *cb,
                      VkDeviceMemory *out) {
    VkMemoryAllocateInfo info = *a;
    if (heaps) {
        assert((a->memoryTypeIndex + 1) % 3 == heap);
        info.memoryTypeIndex = real_type;
    }
    ++attempts;
    if (mock_host_types) {
        chosen_type = a->memoryTypeIndex;
        if (cached_denied && chosen_type == 1)
            return VK_ERROR_OUT_OF_DEVICE_MEMORY;
        info.memoryTypeIndex = real_type;
    }
    if (forced)
        return forced;
    if (bytes + a->allocationSize > ceiling)
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    VkResult rc = vkAllocateMemory(d, &info, cb, out);
    if (rc != VK_SUCCESS)
        return rc;
    int i = 0;
    while (i < 128 && handles[i])
        i++;
    assert(i < 128);
    handles[i] = *out;
    sizes[i] = a->allocationSize;
    bytes += sizes[i];
    return rc;
}
static void drop(VkDevice d, VkDeviceMemory mem, const VkAllocationCallbacks *cb) {
    if (mem) {
        int i = 0;
        while (i < 128 && handles[i] != mem)
            i++;
        assert(i < 128);
        bytes -= sizes[i];
        handles[i] = VK_NULL_HANDLE;
    }
    vkFreeMemory(d, mem, cb);
}
static VkResult probe_bind_image(VkDevice d, VkImage i, VkDeviceMemory m, VkDeviceSize o) {
    ++binds;
    return deny_bind ? VK_ERROR_OUT_OF_DEVICE_MEMORY : vkBindImageMemory(d, i, m, o);
}
static VkResult probe_view(VkDevice d, const VkImageViewCreateInfo *info, const VkAllocationCallbacks *cb,
                           VkImageView *out) {
    return deny_view ? VK_ERROR_OUT_OF_HOST_MEMORY : vkCreateImageView(d, info, cb, out);
}
static VkResult probe_sampler(VkDevice d, const VkSamplerCreateInfo *info, const VkAllocationCallbacks *cb,
                              VkSampler *out) {
    return deny_sampler ? VK_ERROR_TOO_MANY_OBJECTS : vkCreateSampler(d, info, cb, out);
}
#define vkCreateImageView probe_view
#define vkCreateSampler probe_sampler
#define vkGetImageMemoryRequirements image_req
#define vkGetImageMemoryRequirements2 image_req2
#define vkBindImageMemory probe_bind_image
#define vkAllocateMemory alloc
#define vkFreeMemory drop
#define vkGetPhysicalDeviceMemoryProperties probe_props
#include "../native/vulkan.c"
// A host without memory to spare: the first budget is all there is.
static uint64_t physical, free_bytes;
void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = physical;
    *available = free_bytes;
}
#define OK(x) assert((x) == VK_SUCCESS)
static Gpu *open_gpu(void) {
    Catalog *catalog = NULL;
    uint32_t count = 0;
    OK(black_catalog_open(&catalog, &count));
    assert(count > 0);
    Gpu *g = NULL;
    OK(black_gpu_create(&g, catalog, 0, 0));
    black_catalog_release(catalog);
    OK(black_gpu_target(g, 8, 8));
    OK(black_gpu_staging(g));
    OK(material(g));
    VkPhysicalDeviceMemoryProperties mp;
    probe_props(g->physical, &mp);
    assert(mp.memoryHeapCount == 1);
    real_type = 0;
    while (real_type < mp.memoryTypeCount &&
           !(mp.memoryTypes[real_type].propertyFlags & VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT))
        ++real_type;
    assert(real_type < mp.memoryTypeCount);
    return g;
}
// A buffer can fit even when rounding up to the next allocation step cannot.
static void growth_headroom(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t initial = m->limit = 128u << 20, request = 4u << 20;
    m->bytes = initial;
    physical = 8ull << 30;
    free_bytes = (1ull << 30) + request - 1;
    assert(reserve_bytes(g, request) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->limit == initial && m->bytes == initial);
    ++free_bytes;
    OK(reserve_bytes(g, request));
    assert(m->limit == initial + request && m->bytes == m->limit);
    free_bytes = 1ull << 30;
    assert(reserve_bytes(g, 1) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    free_bytes = 1ull << 31;
    physical = 2 * m->bytes;
    assert(reserve_bytes(g, 1) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    physical = 8ull << 30;
    OK(reserve_bytes(g, 1));
    assert(m->limit == 2 * initial);
    physical = free_bytes = m->bytes = 0;
    black_gpu_destroy(g);
    assert(!bytes);
}

static uint64_t recovered, requested;
static unsigned page_calls;
static uintptr_t guest_pages(uintptr_t base, uintptr_t len, uintptr_t cursor, uint64_t goal) {
    assert(base == 0 && len == (192ull << 30) && cursor == (page_calls ? (2u << 20) : 0));
    ++page_calls;
    requested = goal;
    free_bytes += recovered;
    if (ceiling != UINT64_MAX)
        ceiling += recovered;
    return 2u << 20;
}

// The policy under test depends on the guest's UMA flag. Exercise both
// branches even on CPU Vulkan devices, which don't identify as integrated.
static void guest_memory11(Gpu *g, int shared) {
    uint64_t flags = g->adapter->d3d12;
    g->adapter->d3d12 = shared ? flags | UMA12 : flags & ~(uint64_t)UMA12;
    black_gpu_guest(g, 0, 192ull << 30, guest_pages);
    g->adapter->d3d12 = flags;
    assert(g->pageout == (shared ? guest_pages : NULL));
}

// Growth for a real target has to wait for actual host headroom. Advice
// may succeed but reclaim nothing. The next decision must still use the
// physical cap, not the number of bytes submitted to the kernel.
static void guest_headroom(void) {
    Gpu *g = open_gpu();
    g->tiles.late_clears11 = 0; // Test an immediate clear with the deferred path disabled.
    struct Material *m = g->material;
    const size_t initial = m->limit = 2818572288ull;
    const size_t live = m->bytes = 2818385528ull;
    const size_t request = 3040u * 1904 * 4;
    physical = 11763838976ull;
    free_bytes = 662245376;
    const float rgba[] = {0, 1, 0, 1};
    OK(black_gpu_attachment11(g, 0, 3040, 1904, 28, 1, 0));
    OK(black_gpu_attachment_srv11(g, 1, 0, 28, 0, 1));
    uint64_t serial = m->objects[0].serial;
    assert(black_gpu_clear_target11(g, 0, 28, 0, rgba) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->limit == initial && m->bytes == live && !m->objects[0].memory);
    guest_memory11(g, 1);
    int drained = 0;
    ResourceKey key = {.kind = SAMPLED_TEXTURE};
    assert(charge_resource11(g, key, 257u << 20, &drained) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    physical = 2 * live;
    assert(black_gpu_clear_target11(g, 0, 28, 0, rgba) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!page_calls);
    physical = 11763838976ull;
    assert(black_gpu_clear_target11(g, 0, 28, 0, rgba) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(page_calls == 1 && requested >= (1ull << 30) + request);
    assert(m->limit == initial && m->bytes == live && !m->objects[0].memory);
    assert(black_gpu_clear_target11(g, 0, 28, 0, rgba) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(page_calls == 1 && serial == m->objects[0].serial);
    g->batch += 120;
    recovered = (1ull << 30) + request - free_bytes;
    OK(black_gpu_clear_target11(g, 0, 28, 0, rgba));
    assert(page_calls == 2 && m->limit == live + request && m->bytes == m->limit);
    assert(!drained && !m->budget_denied11 && m->objects[0].serial == serial);
    free_bytes = 2ull << 30;
    OK(black_gpu_stage_buffer(g, 2, request));
    StageCopy copy = {.src = 0, .width = 3040, .height = 1904, .pitch = 3040 * 4};
    OK(black_gpu_stage_copy(g, 2, &copy, NULL));
    int pending = 0;
    uint8_t *out = malloc(request);
    assert(out);
    OK(black_gpu_stage_read(g, 2, out, request, 1, &pending));
    assert(!pending && page_calls == 2);
    for (size_t i = 0; i < request; i += 4)
        assert(!out[i] && out[i+1] == 255 && !out[i+2] && out[i+3] == 255);
    free(out);
    printf("guest headroom preserved %zu pixels with %u requests\n", request / 4, page_calls);
    m->bytes -= live;
    physical = free_bytes = recovered = page_calls = 0;
    black_gpu_destroy(g);
    assert(!bytes);
}

// Give every byte lane noise, including when compressed as separate planes.
static uint32_t noise_word11(uint32_t i) {
    uint32_t x = i * 0x9e3779b9u;
    x = (x ^ (x >> 16)) * 0x85ebca6bu;
    x = (x ^ (x >> 13)) * 0xc2b2ae35u;
    return x ^ (x >> 16);
}

static uint8_t noise_byte11(unsigned i) {
    return (uint8_t)(noise_word11(i / 4) >> ((i % 4) * 8));
}

static void cold_packets(void) {
    // One literal, eight overlapping copies at distance one, five final literals.
    uint8_t encoded[] = {0x14, 'a', 1, 0, 0x50, 't', 'a', 'i', 'l', '!'};
    uint8_t result[14];
    assert(lz_unpack11(encoded, sizeof(encoded), result, sizeof(result)));
    assert(!memcmp(result, "aaaaaaaaatail!", sizeof(result)));
    for (size_t i = 0; i < sizeof(encoded); ++i)
        assert(!lz_unpack11(encoded, i, result, sizeof(result)));
    encoded[2] = 0;
    assert(!lz_unpack11(encoded, sizeof(encoded), result, sizeof(result)));
    encoded[2] = 2;
    assert(!lz_unpack11(encoded, sizeof(encoded), result, sizeof(result)));
    const uint8_t bad_lengths[] = {0xf0, 255, 255};
    assert(!lz_unpack11(bad_lengths, sizeof(bad_lengths), result, sizeof(result)));
    const uint8_t bad_match[] = {0x1f, 1, 1, 0, 255};
    assert(!lz_unpack11(bad_match, sizeof(bad_match), result, sizeof(result)));

    // A repeated packet, a dictionary packet, noise and a short tail. Read
    // in strips that cut through each packet instead of aligning to its end.
    size_t size = HISTORY11 * 3 + 240;
    uint8_t *src = malloc(size), *out = malloc(size), *buf = malloc(size + 1);
    assert(src && out && buf);
    // An isolated edit on a flat clear must not cost one packet per
    // dictionary window. Exercise both edges and a dictionary boundary.
    for (size_t block = 1; block <= 16; block *= 2) {
        size_t offsets[] = {0, HISTORY11 - block, HISTORY11, size - block};
        for (unsigned i = 0; i < 4; ++i) {
            memset(src, 87, size);
            src[offsets[i]] = 33;
            uint8_t *dst = buf;
            assert(pack_content11(&dst, buf + 3 * (4 + block), src, size, block, 1));
            PackedRead11 read = {.src = buf, .length = dst - buf};
            assert(unpack_blocks11(&read, out, size, block));
            assert(!read.length && !read.left && !read.scratch && !memcmp(src, out, size));
        }
    }
    memset(src, 87, HISTORY11);
    for (size_t i = HISTORY11; i < size; ++i)
        src[i] = i < 2 * HISTORY11 ? (uint8_t)(i % 233) : noise_byte11(i);
    for (size_t block = 1; block <= 16; block *= 2) {
        uint8_t *dst = buf + 1;
        assert(pack_blocks11(&dst, buf + size, src, size, block));
        size_t length = dst - (buf + 1);
        assert(length < size / 2);
        PackedRead11 p = {.src = buf + 1, .length = length};
        size_t step = 113 * block;
        for (size_t i = 0; i < size; i += step)
            assert(unpack_blocks11(&p, out + i, size - i < step ? size - i : step, block));
        assert(!p.left && !p.length && p.scratch && !memcmp(src, out, size));
        free(p.scratch);
        p = (PackedRead11){.src = buf + 1, .length = length - 1};
        assert(!unpack_blocks11(&p, out, size, block));
        free(p.scratch);
        dst = buf + 1;
        assert(!pack_blocks11(&dst, buf + 1 + block + 3, src, size, block));
        // A mip with no matches still fits in one literal packet.
        size_t noisy = HISTORY11 + 240;
        dst = buf;
        assert(pack_blocks11(&dst, buf + noisy + 4, src + 2 * HISTORY11, noisy, block));
        p = (PackedRead11){.src = buf, .length = dst - buf};
        assert(unpack_blocks11(&p, out, noisy, block));
        assert(!p.left && !p.length && !memcmp(src + 2 * HISTORY11, out, noisy));
        free(p.scratch);
    }
    for (unsigned i = 0; i < 4; ++i) {
        uint32_t header = (i << 30) | (i == 0 ? 0 : HISTORY11 + 1);
        memcpy(buf, &header, sizeof(header));
        PackedRead11 p = {.src = buf, .length = sizeof(header)};
        assert(!unpack_blocks11(&p, out, 1, 1));
        free(p.scratch);
    }
    free(buf);
    free(out);
    free(src);
    puts("cold packets: split reads, overlap, truncation and invalid offsets OK");
}

// Preserve the old uniform and use small transfer bands when only the
// minimum page fits, even if no full-size upload was affordable initially.
static void guest_transfers(int has_room) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    guest_memory11(g, 1);
    physical = 8ull << 30;
    const size_t frame = 256u * 256u * 4;
    OK(black_gpu_uniform(g, 0, 256));
    OK(black_gpu_texture(g, 1, 256, 256, 28, 1, 1, 0, 0));
    OK(black_gpu_stage_buffer(g, 2, frame));
    const size_t live = m->limit - m->bytes;
    m->bytes += live;
    free_bytes = 512u << 20;
    recovered = HOST_RESERVE + 512 - free_bytes;
    Resource *r = &m->objects[0];
    memset(uniform_slice11(r), 0x6e, 256);
    OK(resize_uniform11(g, r, 512, 512, 1));
    assert(page_calls == 1);
    for (unsigned i = 0; i < 512; ++i)
        assert(uniform_slice11(r)[i] == (i < 256 ? 0x6e : 0));
    free_bytes = has_room ? HOST_RESERVE + MIN_UPLOAD11 : 512u << 20;
    recovered = HOST_RESERVE + MIN_UPLOAD11 - free_bytes;
    uint8_t *src = malloc(frame), *dst = malloc(frame);
    assert(src && dst);
    for (size_t i = 0; i < frame; ++i)
        src[i] = noise_byte11(i);
    const Pixels px = {.data = src, .size = frame, .pitch = 1024};
    OK(black_gpu_pixels(g, 1, 0, 1, NULL, &px));
    assert(page_calls == (has_room ? 1u : 2u) && m->uploads && m->uploads->staging.size == MIN_UPLOAD11);
    StageCopy copy = {.src = 1, .width = 256, .height = 256, .pitch = 1024};
    OK(black_gpu_stage_copy(g, 2, &copy, NULL));
    int pending = 0;
    OK(black_gpu_stage_read(g, 2, dst, frame, 1, &pending));
    assert(!pending && !memcmp(dst, src, frame));
    free(src);
    free(dst);
    m->bytes -= live;
    physical = free_bytes = recovered = page_calls = 0;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("uniform and banded transfer under shared pressure OK");
}

static void guest_heaps12(void) {
    Gpu *g = open_gpu();
    uint64_t initial = bytes;
    physical = 8ull << 30;
    free_bytes = 512u << 20;
    recovered = 768u << 20;
    Heap12 *h;
    Surface12 *image;
    // Even at low available RAM, a smaller allocation takes priority.
    guest_memory11(g, 1);
    ceiling = bytes + (1u << 20);
    OK(black_heap_create12(g, DEFAULT12, 65536, 0, &h));
    black_heap_release12(g, h);
    OK(create_image12(g, 3, 32, 32, 1, 1, 28, 0, 1, &image));
    assert(!image->block && image->target.texture && !page_calls);
    black_surface_release12(g, image);
    assert(bytes == initial);
    ceiling = bytes;
    forced = VK_ERROR_DEVICE_LOST;
    assert(black_heap_create12(g, DEFAULT12, 65536, 0, &h) == VK_ERROR_DEVICE_LOST);
    forced = VK_SUCCESS;
    guest_memory11(g, 0);
    assert(black_heap_create12(g, DEFAULT12, 65536, 0, &h) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!page_calls && bytes == initial);
    guest_memory11(g, 1);
    free_bytes = 2ull << 30;
    assert(black_heap_create12(g, DEFAULT12, 65536, 0, &h) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!page_calls);
    free_bytes = 512u << 20;
    OK(black_heap_create12(g, DEFAULT12, 65536, 0, &h));
    assert(page_calls == 1 && h->pool->size == 65536);
    black_heap_release12(g, h);
    free_bytes = 512u << 20;
    ceiling = bytes;
    OK(create_image12(g, 3, 2048, 1024, 1, 1, 28, 0, 1, &image));
    assert(page_calls == 2 && image->target.texture);
    black_surface_release12(g, image);
    assert(bytes == initial);
    free_bytes = 512u << 20;
    ceiling = bytes;
    recovered = 0;
    assert(black_heap_create12(g, DEFAULT12, 65536, 0, &h) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(black_heap_create12(g, DEFAULT12, 65536, 0, &h) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(page_calls == 3 && bytes == initial);
    physical = free_bytes = page_calls = 0;
    ceiling = UINT64_MAX;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("D3D12 recovery, exact allocation, UMA and error checks OK");
}

// Reading several GPU-written records from one batch only needs one
// submission. A later write still has to become visible before the CPU
// reads its new contents, even with the same handle and offset.
static void storage_readbacks11(void) {
    Gpu *g = open_gpu();
    uint32_t data[8], record[5];
    OK(black_gpu_argument_buffer11(g, 0, sizeof(data), 0x88));
    OK(black_gpu_structured11(g, 1, sizeof(data), 4, 0x88));
    OK(black_gpu_argument_buffer11(g, 2, sizeof(data), 0x88));
    for (uint32_t round = 0; round < 3; ++round) {
        OK(begin(g));
        uint64_t batch = g->batch;
        for (uint32_t id = 0; id < 3; ++id) {
            for (unsigned i = 0; i < 8; ++i)
                data[i] = 1000 * round + 100 * id + i;
            Resource *r = &g->material->objects[id];
            vkCmdUpdateBuffer(g->cmd, r->uniform.buffer, 0, sizeof(data), data);
            r->referenced = batch;
            r->initialized = 1;
        }
        assert(black_gpu_arguments11(g, 0, 16, sizeof(record), record) == VK_ERROR_INITIALIZATION_FAILED);
        assert(g->recording);
        OK(black_gpu_arguments11(g, 0, 4, sizeof(record), record));
        assert(!g->pending && !g->recording);
        for (unsigned i = 0; i < 5; ++i)
            assert(record[i] == 1000 * round + i + 1);
        OK(black_gpu_read_storage11(g, 1, 8, sizeof(record), (uint8_t *)record));
        for (unsigned i = 0; i < 5; ++i)
            assert(record[i] == 1000 * round + 102 + i);
        OK(black_gpu_arguments11(g, 2, 0, 12, record));
        assert(!memcmp(data, record, 12));
        assert(black_gpu_arguments11(g, 1, 0, 12, record) == VK_ERROR_INITIALIZATION_FAILED);
        assert(black_gpu_read_storage11(g, 1, 28, 8, (uint8_t *)record) == VK_ERROR_INITIALIZATION_FAILED);
        assert(g->batch == batch);
    }
    puts("storage readback: three buffers, one submit per write batch OK");
    black_gpu_destroy(g);
    assert(!bytes);
}

static void scenario(int kind, int submit) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t limit = m->limit;
    const float color[] = {1.0f, 0.0f, 1.0f, 1.0f};
    OK(black_gpu_clear(g, color));
    uint8_t rgba[65536];
    memset(rgba, 0x82, sizeof(rgba));
    const Pixels px = {.data = rgba, .size = sizeof(rgba), .pitch = 512};
    OK(black_gpu_texture(g, 0, 128, 128, 28, 1, 1, 0, 0));
    OK(black_gpu_texture(g, 1, 128, 128, 28, 1, 1, 0, 0));
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &px));
    OK(black_gpu_pixels(g, 1, 0, 1, NULL, &px));
    OK(black_gpu_material_release(g, 1));
    OK(black_gpu_texture(g, 1, 512, 512, 28, 1, 1, 0, 0));
    OK(black_gpu_material_release(g, 1));
    assert(m->cache[SAMPLED_TEXTURE].count == 1);
    Upload *upload = m->uploads;
    if (submit) {
        int pending = 0;
        OK(black_gpu_flush11(g, &pending));
        assert(pending);
    }
    ceiling = bytes;
    attempts = 0;
    int rc = kind == 0   ? black_gpu_texture(g, 1, 64, 64, 28, 1, 1, 0, 0)
             : kind == 1 ? black_gpu_attachment11(g, 1, 64, 64, 28, 1, 0)
                         : black_gpu_depth11(g, 1, 64, 64, 20, 0x40, 1, 1);
    char detail[384] = {0};
    assert(!black_gpu_material_pressure11(g, detail, sizeof(detail)));
    printf("kind=%d rc=%d attempts=%u real_bytes_before=%llu real_bytes_after=%llu %s\n", kind, rc, attempts,
           (unsigned long long)ceiling, (unsigned long long)bytes, detail);
    assert(m->limit == limit && m->retired_count == 1 && m->uploads == upload && upload->cursor == 131072);
    assert(rc == 0 && attempts == 2 && m->cache[SAMPLED_TEXTURE].count == 0);
    assert(bytes < ceiling && m->reclaimed11 == 1048576 && m->oom_heap11 == 0 && m->objects[1].view);
    ceiling = UINT64_MAX;
    if (submit)
        OK(black_gpu_resume11(g, 1));
    OK(black_gpu_stage_buffer(g, 2, sizeof(rgba)));
    StageCopy copy = {.src = 0, .width = 128, .height = 128, .pitch = 512};
    OK(black_gpu_stage_copy(g, 2, &copy, NULL));
    int pending = 0;
    uint8_t data[65536];
    OK(black_gpu_stage_read(g, 2, data, sizeof(data), 1, &pending));
    assert(!pending && !memcmp(rgba, data, sizeof(rgba)));
    assert(!m->retired_count);
    attempts = 0;
    ceiling = bytes;
    OK(black_gpu_texture(g, 3, 32, 32, 28, 1, 1, 0, 0));
    assert(attempts == 2 && m->uploads == upload && m->reclaimed11 == 65536);
    ceiling = UINT64_MAX;
    printf("preserved=16384px post_fence_reclaimed=%zu\n", m->reclaimed11);
    black_gpu_destroy(g);
    assert(!bytes);
}
// Two complete uploads fit one at a time. Keep the images live but
// recycle the submission's transfer pages without changing the budget.
static void upload_pressure(int on_creation, int general) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    static uint8_t rgba[256 * 256 * 4], result[sizeof(rgba)];
    const Pixels px = {.data = rgba, .size = sizeof(rgba), .pitch = 1024};
    const size_t limit = m->limit = 3 * sizeof(rgba);
    OK(black_gpu_texture(g, 0, 256, 256, 28, 1, 1, 0, 0));
    OK(black_gpu_texture(g, 1, 256, 256, 28, 1, 1, 0, 0));
    memset(rgba, 0x31, sizeof(rgba));
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &px));
    uint64_t first = g->batch;
    VkImageLayout layout = g->current->layout;
    // No command in this batch references the window image.
    if (general)
        g->current->layout = VK_IMAGE_LAYOUT_GENERAL;
    assert(m->bytes == limit);
    if (on_creation) {
        if (on_creation == 2) {
            assert(black_gpu_structured11(g, 2, 2 * sizeof(rgba), 16, 8) ==
                   VK_ERROR_OUT_OF_DEVICE_MEMORY);
            assert(g->batch == first && g->recording && !g->pending);
            OK(black_gpu_structured11(g, 2, sizeof(rgba), 16, 8));
        } else {
            OK(black_gpu_texture(g, 2, 256, 256, 28, 1, 1, 0, 0));
        }
        assert(m->bytes == limit && m->limit == limit);
        OK(black_gpu_material_release(g, 2));
    }
    memset(rgba, 0x92, sizeof(rgba));
    OK(black_gpu_pixels(g, 1, 0, 1, NULL, &px));
    assert(g->batch == first + 1 && m->limit == limit && m->bytes == limit);
    // A request larger than all reclaimable pages still fails without a stall.
    assert(black_gpu_texture(g, 2, 512, 256, 28, 1, 1, 0, 0) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(g->batch == first + 1 && g->recording && !g->pending);
    OK(black_gpu_stage_buffer(g, 2, sizeof(rgba)));
    if (general) {
        assert(g->current->layout == VK_IMAGE_LAYOUT_GENERAL);
        g->current->layout = layout;
    }
    for (unsigned i = 0; i < 2; ++i) {
        StageCopy copy = {.src = i, .width = 256, .height = 256, .pitch = 1024};
        OK(black_gpu_stage_copy(g, 2, &copy, NULL));
        int pending = 0;
        OK(black_gpu_stage_read(g, 2, result, sizeof(result), 1, &pending));
        memset(rgba, i ? 0x92 : 0x31, sizeof(rgba));
        assert(!pending && !memcmp(rgba, result, sizeof(rgba)));
    }
    printf("pressure creation=%d limit=%zu preserved=131072px\n", on_creation, limit);
    black_gpu_destroy(g);
    assert(!bytes);
}

// The image and its readback buffer fit, but only a fraction of the
// upload can be in flight. Exercise row padding and the last short block.
static void large_upload(uint32_t format, size_t transfer) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const uint32_t width = format == 77 ? 2048 : 1024;
    const uint32_t height = format == 77 ? 2047 : 1024;
    const uint32_t row = format == 77 ? 8192 : 4096;
    const uint32_t pitch = row + 16, rows = (4u << 20) / row;
    uint8_t *data = malloc(pitch * rows), *result = malloc(row * rows);
    assert(data && result);
    for (unsigned y = 0; y < rows; ++y)
        for (unsigned x = 0; x < pitch; ++x)
            data[y * pitch + x] = (uint8_t)(x + y * 7 + (y >> 8));
    const size_t limit = m->limit = 2 * row * rows + transfer;
    OK(black_gpu_texture(g, 0, width, height, format, 1, 1, 0, 0));
    OK(black_gpu_stage_buffer(g, 1, row * rows));
    const Pixels px = {.data = data, .size = pitch * (rows - 1) + row, .pitch = pitch};
    const uint32_t box[] = {0, 0, width, height};
    const uint32_t dim = format == 77 ? 4 : 1;
    const uint32_t inner[] = {width / 4, dim, width / 2, (rows - 2) * dim};
    OK(begin(g));
    uint64_t first = g->batch;
    // A first partial write still needs its untouched pixels initialized.
    assert(black_gpu_pixels(g, 0, 0, 1, inner, &px) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!m->objects[0].initialized && g->batch == first);
    black_gpu_guest(g, 0, 192ull << 30, guest_pages);
    physical = 8ull << 30;
    free_bytes = 512u << 20;
    OK(black_gpu_pixels(g, 0, 0, 1, box, &px));
    assert(!page_calls);
    physical = free_bytes = 0;
    assert(m->limit == limit && m->bytes <= limit && g->batch == first + (rows - 1) / (transfer / row));
    StageCopy copy = {.src = 0, .width = width, .height = height, .pitch = row};
    OK(black_gpu_stage_copy(g, 1, &copy, NULL));
    int pending = 0;
    OK(black_gpu_stage_read(g, 1, result, row * rows, 1, &pending));
    assert(!pending);
    for (unsigned y = 0; y < rows; ++y)
        assert(!memcmp(data + y * pitch, result + y * row, row));
    OK(black_gpu_pixels(g, 0, 0, 1, inner, &px));
    OK(black_gpu_stage_copy(g, 1, &copy, NULL));
    OK(black_gpu_stage_read(g, 1, result, row * rows, 1, &pending));
    assert(!pending && m->limit == limit && m->bytes <= limit);
    for (unsigned y = rows; y-- > 0;) {
        uint8_t *expected = data + y * pitch;
        if (y && y + 1 < rows)
            memcpy(expected + row / 4, data + (y - 1) * pitch, row / 2);
        assert(!memcmp(expected, result + y * row, row));
    }
    printf("large upload format=%u limit=%zu preserved=%u bytes\n", format, limit, row * rows);
    free(data);
    free(result);
    black_gpu_destroy(g);
    assert(!bytes);
}

// A large collection of sampled textures need not occupy its full device
// allocation before first use. The application can recycle its source at once.
static void cold_upload(uint32_t format, int limited, int streamed) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const uint32_t side = 1024, levels = 11;
    const TexelBlock block = black_gpu_load_layout11(g, format);
    size_t size = 0;
    Pixels px[11];
    for (unsigned i = 0; i < levels; ++i) {
        unsigned n = blocks(side >> i, block.dim);
        px[i] = (Pixels){.pitch = n * block.bytes, .size = n * n * block.bytes};
        size += px[i].size;
    }
    uint8_t *data = malloc(size), *expected = malloc(size), *out = malloc(px[0].size);
    assert(data && expected && out);
    size_t pos = 0;
    for (unsigned i = 0; i < levels; ++i) {
        px[i].data = data + pos;
        for (size_t j = 0; j < px[i].size; ++j)
            data[pos + j] = (uint8_t)(i + (j % 1024 < 97 ? j : j % block.bytes));
        data[pos + px[i].size - 1] = 220 + i;
        pos += px[i].size;
    }
    memcpy(expected, data, size);
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + 3 * size;
    OK(black_gpu_texture(g, 0, side, side, format, levels, 1, 0, 0));
    if (streamed) {
        ceiling = bytes;
        for (unsigned i = 0; i < levels; ++i) {
            const uint32_t box[] = {0, 0, side >> i, side >> i};
            OK(black_gpu_pixels(g, 0, i, 1, i % 2 ? NULL : box, &px[i]));
            assert(m->objects[0].packed11 && !m->objects[0].memory && bytes == ceiling);
        }
        ceiling = UINT64_MAX;
    } else {
        OK(black_gpu_pixels(g, 0, 0, levels, NULL, px));
    }
    memset(data, 0x23, size);
    assert(m->bytes > prior && m->bytes - prior < size / 2 && !m->uploads);
    size_t saved = m->bytes;
    OK(black_gpu_stage_buffer(g, 1, px[0].size));
    // A host read must not need a device image. Exercise both separate
    // packets and multiple levels in the same upload.
    ceiling = bytes;
    StageCopy copy = {.src = 0, .width = side, .height = side, .pitch = px[0].pitch};
    for (unsigned i = 0; i < levels; ++i) {
        copy.level = i;
        copy.width = copy.height = side >> i;
        copy.pitch = px[i].pitch;
        OK(black_gpu_stage_copy(g, 1, &copy, NULL));
        int pending;
        OK(black_gpu_stage_read(g, 1, out, px[0].size, 0, &pending));
        assert(!pending && !memcmp(out, expected + (px[i].data - data), px[i].size));
    }
    assert(m->objects[0].packed11 && m->packed_reads11 == size && !m->uploads);
    StageCopy rect = {.src = 0, .level = 1, .x = 13 * block.dim, .y = 9 * block.dim,
                      .width = 45 * block.dim, .height = 65 * block.dim,
                      .offset = 4 * block.bytes, .pitch = 48 * block.bytes};
    OK(black_gpu_stage_copy(g, 1, &rect, data));
    int waiting;
    OK(black_gpu_stage_read(g, 1, out, px[0].size, 0, &waiting));
    for (unsigned y = 0; y < 65; ++y)
        memcpy(data + rect.offset + y * rect.pitch,
               expected + px[0].size + (9 + y) * px[1].pitch + 13 * block.bytes, 45 * block.bytes);
    assert(!waiting && !memcmp(data, out, px[0].size) && m->objects[0].packed11);
    // A failed hardware allocation still leaves all levels retryable.
    assert(restore_texture11(g, 0) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->bytes == saved + px[0].size);
    ceiling = UINT64_MAX;
    // The device image fits, but even its top mip exceeds one available
    // staging page. Runs and literals must survive both row and mip splits.
    if (limited)
        m->limit = m->bytes + size + (160u << 10);
#ifdef VK_EXT_host_image_copy
    // Always test split transfers even on adapters with host copies.
    if (limited == 1)
        g->host_copy11 = NULL;
#endif
    OK(begin(g));
    uint64_t first = g->batch;
    OK(restore_texture11(g, 0));
    for (unsigned i = 0; i < levels; ++i) {
        copy.level = i;
        copy.width = copy.height = side >> i;
        copy.pitch = px[i].pitch;
        OK(black_gpu_stage_copy(g, 1, &copy, NULL));
        assert(m->bytes <= m->limit);
        if (limited && !i) {
            if (limited == 2 && m->host_restored11)
                assert(g->batch == first && m->host_restored11 <= size && (streamed || m->host_restored11 == size));
            else
                assert(g->batch > first);
        }
        int pending = 0;
        OK(black_gpu_stage_read(g, 1, out, px[0].size, 1, &pending));
        assert(!pending && !memcmp(out, expected + (px[i].data - data), px[i].size));
    }
    printf("cold upload format=%u levels=%u original=%zu packed=%zu\n", format, levels, size, saved - prior);
    free(out);
    free(expected);
    free(data);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

// Exercise the first use on each distinct path and reuse the same descriptor
// IDs. A subregion write must preserve the rest of the image.
static void cold_access(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (32u << 20);
    enum { side = 256, size = side * side * 4 };
    uint8_t *data = malloc(size), *out = malloc(size);
    assert(data && out);
    Pixels px = {.data = data, .size = size, .pitch = side * 4};
    const uint32_t whole[] = {0, 0, side, side};
    for (unsigned i = 0; i < 5; ++i) {
        memset(data, 41 + i, size);
        OK(black_gpu_texture(g, i, side, side, 28, 1, 1, 0, 0));
        // Explicit full-resource boxes are common for UpdateSubresource.
        OK(black_gpu_pixels(g, i, 0, 1, i == 1 || i == 2 ? whole : NULL, &px));
        assert(m->objects[i].packed11 && !m->objects[i].image);
    }
    // Release with no Vulkan work. Reuse with an alias predating the upload.
    OK(black_gpu_material_release(g, 4));
    assert(!m->objects[4].serial && !m->objects[4].packed11);
    OK(black_gpu_texture(g, 4, side, side, 28, 1, 1, 0, 0));
    OK(black_gpu_mip_view(g, 5, 4, 0, 1, 0, 1, VIEW_2D, 28));
    OK(black_gpu_pixels(g, 4, 0, 1, NULL, &px));
    assert(m->objects[4].packed11 && m->objects[5].pending_image11);
    OK(black_gpu_mip_view(g, 6, 3, 0, 1, 0, 1, VIEW_2D, 28));
    assert(m->objects[3].packed11 && m->objects[6].pending_image11);
    for (uint32_t alias = 5; alias <= 6; ++alias) {
        Binding binding = {.number = 0, .layers = 1};
        DescriptorLayout *set;
        Descriptors *entry;
        OK(material_layout(g, &binding, 1, DRAW11, &set));
        OK(descriptor_set(g, set, &alias, 1, &entry));
        assert(texture_view_ready(m, &m->objects[alias], 1));
    }
    TextureCopy copy = {.src = 0, .dst = 1, .levels = 1, .layers = 1, .dx = 8, .dy = 2,
                        .width = 16, .height = 4, .dst_width = 16, .dst_height = 4};
    OK(black_gpu_copy_texture11(g, &copy));
    OK(black_gpu_stage_buffer(g, 7, size));
    StageCopy read = {.src = 1, .width = side, .height = side, .pitch = side * 4};
    int pending = 0;
    OK(black_gpu_stage_copy(g, 7, &read, NULL));
    OK(black_gpu_stage_read(g, 7, out, size, 1, &pending));
    memset(data, 42, size);
    for (int y = 2; y < 6; ++y)
        memset(data + y * px.pitch + 8 * 4, 41, 16 * 4);
    assert(!pending && !memcmp(data, out, size));
    uint32_t box[] = {3, 2, 1, 1};
    OK(black_gpu_pixels(g, 2, 0, 1, box, &px));
    read.src = 2;
    OK(black_gpu_stage_copy(g, 7, &read, NULL));
    OK(black_gpu_stage_read(g, 7, out, size, 1, &pending));
    memset(data, 43, size);
    memset(data + 2 * px.pitch + 3 * 4, 42, 4);
    assert(!pending && !memcmp(data, out, size));
    Binding binding = {.number = 0, .layers = 1};
    uint32_t id = 8;
    for (int kind = DRAW11; kind <= DISPATCH11; ++kind) {
        DescriptorLayout *set;
        OK(material_layout(g, &binding, 1, kind, &set));
        for (int pass = 0; pass < 2; ++pass) {
            memset(data, pass + 33, size);
            OK(black_gpu_texture(g, id, side, side, 28, 1, 1, 0, 0));
            OK(black_gpu_pixels(g, id, 0, 1, NULL, &px));
            assert(m->objects[id].packed11);
            Descriptors *entry;
            OK(descriptor_set(g, set, &id, 1, &entry));
            assert(m->objects[id].image && entry->serial >= m->objects[id].serial);
            OK(black_gpu_material_release(g, id));
        }
    }
    // Incompressible data takes the ordinary route.
    for (unsigned i = 0; i < size; ++i)
        data[i] = noise_byte11(i);
    OK(black_gpu_texture(g, id, side, side, 28, 1, 1, 0, 0));
    OK(black_gpu_pixels(g, id, 0, 1, NULL, &px));
    assert(!m->objects[id].packed11 && m->objects[id].image);
    free(out);
    free(data);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("cold use: partial copy, update, aliases, binding, reuse and fallback OK");
}

// A partial write to a previously packed mip must preserve the surrounding
// texels, the top level and later levels, even after a failed restoration.
static void cold_mip_edit(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (32u << 20);
    enum { side = 256, size = side * side * 4 };
    uint8_t *data = malloc(size), *out = malloc(size);
    assert(data && out);
    OK(black_gpu_texture(g, 0, side, side, 28, 3, 1, 0, 0));
    for (unsigned i = 0; i < 3; ++i) {
        memset(data, 37 + i, size);
        Pixels px = {.data = data, .size = size >> (2 * i), .pitch = (side * 4) >> i};
        OK(black_gpu_pixels(g, 0, i, 1, NULL, &px));
    }
    assert(m->objects[0].packed11);
    const uint32_t box[] = {7, 2, 1, 1};
    memset(data, 255, 4);
    Pixels pixel = {.data = data, .size = 4, .pitch = 4};
    ceiling = bytes;
    assert(black_gpu_pixels(g, 0, 1, 1, box, &pixel) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->objects[0].packed11);
    ceiling = UINT64_MAX;
    OK(black_gpu_pixels(g, 0, 1, 1, box, &pixel));
    OK(black_gpu_stage_buffer(g, 1, size));
    for (unsigned i = 0; i < 3; ++i) {
        unsigned n = side >> i;
        StageCopy copy = {.src = 0, .level = i, .width = n, .height = n, .pitch = n * 4};
        int pending = 0;
        OK(black_gpu_stage_copy(g, 1, &copy, NULL));
        OK(black_gpu_stage_read(g, 1, out, size, 1, &pending));
        memset(data, 37 + i, size);
        if (i == 1)
            memset(data + (2 * n + 7) * 4, 255, 4);
        assert(!pending && !memcmp(data, out, n * n * 4));
    }
    free(data);
    free(out);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("cold mip edit: retry and preserve adjacent levels OK");
}

// Share an immutable prefix, fork it at a later mip and restore each
// texture separately. In particular a shared upload does not alias writes.
static void cold_shared(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (16u << 20);
    enum { side = 512, size = side * side * 4 };
    uint32_t *data = malloc(size), *out = malloc(size / 4);
    assert(data && out);
    memset(data, 55, size);
    Pixels px = {.data = (uint8_t *)data, .pitch = side * 4, .size = size};
    for (uint32_t i = 0; i < 3; ++i)
        OK(black_gpu_texture(g, i, side, side, 28, 2, 1, 0, 0));
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &px));
    size_t first = m->bytes - prior;
    assert(first && m->objects[0].packed11);
    m->limit = m->bytes;
    OK(black_gpu_pixels(g, 1, 0, 1, NULL, &px));
    OK(black_gpu_pixels(g, 2, 0, 1, NULL, &px));
    assert(m->bytes == prior + first && m->packed_shared11 == first * 2);
    assert(m->objects[0].packed11->refs == 3);
    m->limit = prior + (16u << 20);
    px.pitch /= 2;
    px.size /= 4;
    for (unsigned i = 0; i < 3; ++i) {
        // The last byte of an eight-byte packet is outside the index samples.
        for (unsigned j = 0; j < size / 16; ++j)
            data[j] = i == 2 ? 0x99223344u : 0x11223344u;
        OK(black_gpu_pixels(g, i, 1, 1, NULL, &px));
    }
    PackedLayer11 *a = m->objects[0].packed11, *b = m->objects[2].packed11;
    assert(a && b && a == m->objects[1].packed11 && b != a);
    assert(packed_bucket11(a) == packed_bucket11(b) && a->previous == b->previous);
    assert(a->refs == 2 && b->refs == 1 && a->previous->refs == 2);
    assert(m->bytes == prior + 3 * first && m->packed_shared11 == 3 * first);
    uint32_t box[] = {3, 0, 1, 1}, value = 0xfedcba98u;
    Pixels pixel = {.data = (uint8_t *)&value, .size = 4, .pitch = 4};
    ceiling = bytes;
    assert(black_gpu_pixels(g, 0, 1, 1, box, &pixel) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->objects[0].packed11 == a && a->refs == 2 && m->bytes == prior + 3 * first);
    ceiling = UINT64_MAX;
    OK(black_gpu_pixels(g, 0, 1, 1, box, &pixel));
    assert(!m->objects[0].packed11 && a->refs == 1 && m->packed_shared11 == first);
    OK(black_gpu_stage_buffer(g, 3, size / 4));
    for (uint32_t id = 0; id < 3; ++id) {
        StageCopy c = {.src = id, .level = 1, .width = side / 2, .height = side / 2, .pitch = px.pitch};
        int pending = 0;
        OK(black_gpu_stage_copy(g, 3, &c, NULL));
        OK(black_gpu_stage_read(g, 3, (uint8_t *)out, size / 4, 1, &pending));
        assert(!pending);
        for (unsigned j = 0; j < size / 16; ++j)
            assert(out[j] == (!id && j == 3 ? value : id == 2 ? 0x99223344u : 0x11223344u));
        OK(black_gpu_material_release(g, id));
    }
    assert(!m->packed_shared11);
    for (size_t i = 0; i < PACKED_SLOTS11; ++i)
        assert(!m->packed_index11[i]);
    m->bytes -= prior;
    free(data);
    free(out);
    black_gpu_destroy(g);
    assert(!bytes);
    puts("shared uploads: hard budget, collision, mip fork, failed restore and independent edit OK");
}

static void cold_copy(int streamed) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (32u << 20);
    enum { side = 512, size = side * side * 4 };
    uint8_t *data = malloc(size * 2), *out = malloc(size);
    assert(data && out);
    for (unsigned id = 0; id < 3; ++id)
        OK(black_gpu_texture(g, id, side, side, 28, 2, 1, 0, 0));
    OK(black_gpu_mip_view(g, 3, 1, 0, 2, 0, 1, VIEW_2D, 28));
    Pixels px[] = {{.data = data, .pitch = side * 4, .size = size},
                   {.data = data + size, .pitch = side * 2, .size = size / 4}};
    memset(data, 12, size * 2);
    OK(black_gpu_pixels(g, 2, 0, 2, NULL, px));
    memset(data, 53, size);
    memset(data + size, 90, size / 4);
    if (streamed) {
        OK(black_gpu_pixels(g, 0, 0, 1, NULL, px));
        OK(black_gpu_pixels(g, 0, 1, 1, NULL, px + 1));
    } else {
        OK(black_gpu_pixels(g, 0, 0, 2, NULL, px));
    }
    TextureCopy copy = {.src = 0, .dst = 1, .levels = 2, .layers = 1,
                        .width = side, .height = side, .dst_width = side, .dst_height = side};
    size_t charge = m->objects[0].bytes;
    uint64_t dst_serial = m->objects[1].serial;
    ceiling = bytes;
    copy.src_mip = 1;
    assert(black_gpu_copy_texture11(g, &copy) == VK_ERROR_INITIALIZATION_FAILED);
    assert(!m->objects[1].packed11);
    copy.src_mip = 0;
    OK(black_gpu_copy_texture11(g, &copy));
    assert(m->objects[1].serial == dst_serial && m->objects[3].pending_image11);
    copy.dst = 2;
    OK(black_gpu_copy_texture11(g, &copy));
    OK(black_gpu_copy_texture11(g, &copy));
    assert(m->bytes == prior + charge && !m->uploads && bytes == ceiling);
    assert(m->objects[1].packed11 == m->objects[0].packed11 && m->objects[0].packed11->refs == 3);
    assert(m->packed_shared11 == 2 * charge);
    assert(restore_texture11(g, 3) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    OK(black_gpu_material_release(g, 0));
    assert(m->packed_shared11 == charge);
    ceiling = UINT64_MAX;
    OK(restore_texture11(g, 3));
    assert(m->objects[3].view && !m->packed_shared11 && m->objects[2].packed11);
    OK(black_gpu_stage_buffer(g, 4, size));
    for (unsigned id = 1; id <= 2; ++id) {
        for (unsigned level = 0; level < 2; ++level) {
            StageCopy read = {.src = id, .level = level, .width = side >> level,
                              .height = side >> level, .pitch = px[level].pitch};
            int pending = 0;
            OK(black_gpu_stage_copy(g, 4, &read, NULL));
            OK(black_gpu_stage_read(g, 4, out, size, 1, &pending));
            assert(!pending && !memcmp(out, px[level].data, px[level].size));
        }
    }
    m->bytes -= prior;
    free(out);
    free(data);
    black_gpu_destroy(g);
    assert(!bytes);
    printf("cold CopyResource: streamed=%d, pending view, release and first use OK\n", streamed);
}

static void cold_read_hazard(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (16u << 20);
    enum { side = 256, size = side * side * 4 };
    uint8_t *data = malloc(size);
    assert(data);
    Pixels px = {.data = data, .pitch = side * 4, .size = size};
    for (unsigned i = 0; i < 3; ++i) {
        OK(black_gpu_texture(g, i, side, side, 28, 1, 1, 0, 0));
        if (i == 2)
            break;
        memset(data, 16 + i, size);
        OK(black_gpu_pixels(g, i, 0, 1, NULL, &px));
        assert(m->objects[i].packed11);
    }
    OK(black_gpu_stage_buffer(g, 3, size));
    StageCopy copy = {.src = 0, .width = side, .height = side, .pitch = side * 4};
    OK(black_gpu_stage_copy(g, 3, &copy, NULL));
    assert(!m->objects[3].referenced && m->objects[0].packed11 && m->packed_reads11 == size);
    // An unsubmitted transfer must read the old bytes before a new
    // readback can replace them, even when its source is on the CPU.
    copy.src = 3;
    OK(black_gpu_stage_upload11(g, 2, &copy));
    assert(in_flight(g, m->objects[3].referenced));
    copy.src = 1;
    OK(black_gpu_stage_copy(g, 3, &copy, NULL));
    assert(!m->objects[1].packed11 && m->packed_reads11 == size);
    for (unsigned i = 0; i < 2; ++i) {
        if (i) {
            copy.src = 2;
            OK(black_gpu_stage_copy(g, 3, &copy, NULL));
        }
        int pending;
        OK(black_gpu_stage_read(g, 3, data, size, 1, &pending));
        assert(!pending);
        for (unsigned j = 0; j < size; ++j)
            assert(data[j] == 17 - i);
    }
    m->bytes -= prior;
    free(data);
    black_gpu_destroy(g);
    assert(!bytes);
    puts("cold read: CPU to GPU upload then ordered GPU replacement OK");
}

static void cold_collisions(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (16u << 20);
    enum { side = 256, size = side * side * 4 };
    uint32_t *data = malloc(size);
    assert(data);
    Pixels px = {.data = (uint8_t *)data, .pitch = side * 4, .size = size};
    for (unsigned i = 0; i <= PACKED_WAYS11; ++i) {
        for (unsigned j = 0; j < size / 4; ++j)
            data[j] = i << 24;
        OK(black_gpu_texture(g, i, side, side, 28, 1, 1, 0, 0));
        OK(black_gpu_pixels(g, i, 0, 1, NULL, &px));
        assert(!m->packed_shared11 && m->objects[i].packed11);
    }
    // Releasing the replaced entry must not clear its successor.
    PackedLayer11 *last = m->objects[PACKED_WAYS11].packed11;
    unsigned victim = 0;
    while (victim < PACKED_WAYS11 && m->objects[victim].packed11->slot != last->slot)
        ++victim;
    assert(victim < PACKED_WAYS11);
    OK(black_gpu_material_release(g, victim));
    OK(black_gpu_texture(g, victim, side, side, 28, 1, 1, 0, 0));
    OK(black_gpu_pixels(g, victim, 0, 1, NULL, &px));
    assert(m->objects[victim].packed11 == last && last->refs == 2);
    for (unsigned i = PACKED_WAYS11 + 1; i-- > 0;)
        OK(black_gpu_material_release(g, i));
    assert(!m->packed_shared11 && m->bytes == prior);
    m->bytes -= prior;
    free(data);
    black_gpu_destroy(g);
    assert(!bytes);
    puts("shared uploads: replacement, ID recycling and reverse release OK");
}

// Simulate an asset load with no free device allocations. Only the texture
// actually used later should consume an image and a transfer.
static void cold_views(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (32u << 20);
    enum { side = 1024, size = side * side * 4, count = 160 };
    uint32_t *data = malloc(size), *out = malloc(size);
    assert(data && out);
    for (unsigned i = 0; i < size / 4; ++i)
        data[i] = i / side;
    Pixels px = {.data = (uint8_t *)data, .size = size, .pitch = side * 4};
    ceiling = bytes;
    for (unsigned i = 0; i < count; ++i) {
        uint32_t id = i * 2;
        data[0] = i;
        OK(black_gpu_texture(g, id, side, side, 28, 1, 1, 0, 0));
        assert(!m->objects[id].memory && m->objects[id].pending_image11 == size);
        OK(black_gpu_pixels(g, id, 0, 1, NULL, &px));
        assert(m->objects[id].packed11);
        OK(black_gpu_mip_view(g, id + 1, id, 0, 1, 0, 1, VIEW_2D, 28));
        assert(m->objects[id + 1].pending_image11 && !m->objects[id + 1].view);
    }
    uint32_t alias = count * 2;
    assert(black_gpu_mip_view(g, alias, 0, 1, 1, 0, 1, VIEW_2D, 28) == VK_ERROR_INITIALIZATION_FAILED);
    OK(black_gpu_mip_view(g, alias, 0, 0, 1, 0, 1, VIEW_2D, 28));
    size_t saved = m->bytes;
    assert(saved - prior < size && bytes == ceiling && !m->uploads);
    uint64_t serial = m->objects[0].serial;
    Binding binding = {.number = 0, .layers = 1};
    DescriptorLayout *set;
    Descriptors *entry;
    OK(material_layout(g, &binding, 1, DRAW11, &set));
    assert(descriptor_set(g, set, &alias, 1, &entry) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->bytes == saved && m->objects[0].packed11 && m->objects[alias].pending_image11);
    ceiling = UINT64_MAX;
    OK(descriptor_set(g, set, &alias, 1, &entry));
    uint32_t first = 1;
    OK(descriptor_set(g, set, &first, 1, &entry));
    assert(m->objects[0].serial == serial && m->objects[alias].view == m->objects[first].view);
    for (unsigned i = 1; i < count; ++i)
        assert(m->objects[i * 2].packed11);
    OK(black_gpu_stage_buffer(g, alias + 1, size));
    StageCopy copy = {.src = 0, .width = side, .height = side, .pitch = side * 4};
    int pending = 0;
    OK(black_gpu_stage_copy(g, alias + 1, &copy, NULL));
    OK(black_gpu_stage_read(g, alias + 1, (uint8_t *)out, size, 1, &pending));
    data[0] = 0;
    assert(!pending && !memcmp(out, data, size));
    // An older, still pending view must not access an unrelated replacement.
    OK(black_gpu_material_release(g, 2));
    OK(black_gpu_texture(g, 2, side, side, 28, 1, 1, 0, 0));
    uint32_t stale = 3;
    assert(descriptor_set(g, set, &stale, 1, &entry) == VK_ERROR_INITIALIZATION_FAILED);
    assert(!m->objects[2].memory);
    printf("cold views original=%u packed=%zu initial device bytes=0 restored=1 OK\n",
           size * count, saved - prior);
    free(data);
    free(out);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

// The application sends all mips of one layer at a time. Include more
// than six layers to exercise the out-of-line per-layer masks as well.
static void cold_layers(uint32_t layers, uint32_t cube, int mixed) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    if (cube && layers > 6 && !black_gpu_cube_array11(g)) {
        black_gpu_destroy(g);
        return;
    }
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (32u << 20);
    enum { side = 256, size = side * side * 4 };
    uint8_t *data = malloc(size), *out = malloc(size);
    assert(data && out);
    Pixels px = {.data = data, .size = size, .pitch = side * 4};
    OK(black_gpu_texture(g, 0, side, side, 28, 1, layers, cube, 0));
    assert(m->bytes == prior && m->objects[0].pending_image11 == layers * size && !m->objects[0].memory);
    uint32_t dim = !cube ? VIEW_ARRAY : layers == 6 ? VIEW_CUBE : VIEW_CUBE_ARRAY;
    uint32_t binding = !cube ? UINT32_MAX : layers == 6 ? 6 : UINT32_MAX - 2;
    assert(m->objects[0].range.layers == layers && m->objects[0].range.binding == binding);
    OK(black_gpu_stage_buffer(g, 1, size));
    OK(black_gpu_mip_view(g, 2, 0, 0, 1, 0, layers, dim, 28));
    assert(!m->objects[2].view && m->objects[2].pending_image11 == layers * size);
    for (uint32_t i = 0; i < layers; ++i) {
        memset(data, 91 + i, size);
        if (mixed && i == 2)
            for (unsigned j = 0; j < size; ++j)
                data[j] = noise_byte11(j);
        OK(black_gpu_pixels(g, 0, i, 1, NULL, &px));
        if (!mixed || i < 2)
            assert(m->objects[0].packed11 && !m->objects[0].image);
        else
            assert(!m->objects[0].packed11 && m->objects[0].image);
    }
    if (!mixed) {
        uint32_t alias = 2;
        assert(m->objects[0].packed11 && m->objects[alias].pending_image11);
        Binding b = {.number = 0, .layers = binding};
        DescriptorLayout *set;
        Descriptors *entry;
        OK(material_layout(g, &b, 1, DRAW11, &set));
        OK(descriptor_set(g, set, &alias, 1, &entry));
    }
    OK(restore_texture11(g, 2));
    assert(texture_view_ready(m, &m->objects[2], binding) && texture_view_ready(m, &m->objects[0], binding));
    for (uint32_t i = 0; i < layers; ++i) {
        StageCopy read = {.src = 0, .level = i, .width = side, .height = side, .pitch = side * 4};
        int pending = 0;
        OK(black_gpu_stage_copy(g, 1, &read, NULL));
        OK(black_gpu_stage_read(g, 1, out, size, 1, &pending));
        assert(!pending);
        for (unsigned j = 0; j < size; ++j)
            assert(out[j] == (mixed && i == 2 ? noise_byte11(j) : 91 + i));
    }
    assert(m->objects[0].initialized == 1);
    free(data);
    free(out);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
    printf("cold layers=%u cube=%u fallback=%d OK\n", layers, cube, mixed);
}

// Large render resources often acquire every view before any operation
// actually addresses them. Only a real use should consume their backing.
static void cold_attachment(int storage) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 1536u << 20;
    m->limit = prior + (64u << 20);
    enum { side = 1024, size = side * side * 4 };
    uint8_t *out = malloc(size);
    assert(out);
    const float rgba[4] = {1, 0, 0, 1};
    OK(black_gpu_attachment11(g, 0, side, side, 28, 1, storage));
    OK(black_gpu_attachment_srv11(g, 1, 0, 28, 0, 1));
    OK(black_gpu_mip_view(g, 2, 0, 0, 1, 0, 1, VIEW_2D, 28));
    assert(m->bytes == prior && !m->objects[0].memory);
    uint64_t original = m->objects[0].serial;
    ceiling = bytes;
    g->tiles.late_clears11 = 1;
    OK(black_gpu_clear_target11(g, 0, 28, 0, (float[]){0, 1, 0, 1}));
    OK(black_gpu_clear_target11(g, 0, 28, 0, rgba));
    assert(m->deferred_clears11 == 2 && !m->replayed_clears11);
    assert(black_gpu_clear_target11(g, 0, 28, 1, rgba) == VK_ERROR_INITIALIZATION_FAILED);
    assert(black_gpu_clear_target11(g, 0, 10, 0, rgba) == VK_ERROR_FORMAT_NOT_SUPPORTED);
    assert(black_gpu_set_target11(g, 0, 28, 0) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->bytes == prior && m->objects[0].serial == original && m->objects[0].attachment->plain11);
    ceiling = UINT64_MAX;
    OK(black_gpu_stage_buffer(g, 3, size));
    StageCopy read = {.src = 0, .width = side, .height = side, .pitch = side * 4};
    OK(black_gpu_stage_copy(g, 3, &read, NULL));
    int pending = 0;
    OK(black_gpu_stage_read(g, 3, out, size, 1, &pending));
    assert(!pending && m->objects[0].memory && m->replayed_clears11 == 1);
    for (unsigned i = 0; i < size; i += 4)
        assert(out[i] == 255 && !out[i + 1] && !out[i + 2] && out[i + 3] == 255);
    for (uint32_t id = 1; id <= 2; ++id) {
        Binding binding = {.number = 0, .layers = 1};
        DescriptorLayout *set;
        Descriptors *entry;
        OK(material_layout(g, &binding, 1, DRAW11, &set));
        OK(descriptor_set(g, set, &id, 1, &entry));
        assert(texture_view_ready(m, &m->objects[id], 1));
    }
    free(out);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
    printf("deferred render target storage=%d OK\n", storage);
}

// A compute output can be the first and only user of a texture. A driver
// failure during binding or view creation must not lose its reservation,
// leave a partially written descriptor or charge the image twice.
static void pending_storage(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const size_t prior = m->bytes = 1536u << 20;
    m->limit = prior + (64u << 20);
    enum { side = 1024, size = side * side * 4 };
    OK(black_gpu_texture(g, 0, side, side, 28, 1, 1, 0, 1));
    OK(black_gpu_mip_view(g, 1, 0, 0, 1, 0, 1, VIEW_2D, 28));
    assert(m->bytes == prior && !m->objects[0].memory);
    const Binding binding = {.number = 160, .layers = 1};
    uint32_t id = 1;
    DescriptorLayout *set;
    Descriptors *entry = NULL;
    OK(material_layout(g, &binding, 1, DISPATCH11, &set));
    deny_bind = 1;
    assert(descriptor_set(g, set, &id, 1, &entry) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!entry && m->bytes == prior && !m->objects[0].memory);
    deny_bind = 0;
    deny_view = 1;
    assert(descriptor_set(g, set, &id, 1, &entry) == VK_ERROR_OUT_OF_HOST_MEMORY);
    assert(!entry && m->bytes == prior + size && m->objects[0].memory);
    deny_view = 0;
    OK(descriptor_set(g, set, &id, 1, &entry));
    assert(entry && m->bytes == prior + size && storage_view(m, &m->objects[id], 1));
    // Keep an old view across ID reuse. It cannot bind the replacement.
    OK(black_gpu_texture(g, 2, side, side, 28, 1, 1, 0, 1));
    OK(black_gpu_mip_view(g, 3, 2, 0, 1, 0, 1, VIEW_2D, 28));
    OK(black_gpu_material_release(g, 2));
    OK(black_gpu_texture(g, 2, side, side, 28, 1, 1, 0, 1));
    id = 3;
    assert(descriptor_set(g, set, &id, 1, &entry) == VK_ERROR_INITIALIZATION_FAILED);
    assert(m->bytes == prior + size && !m->objects[2].memory);
    OK(black_gpu_material_release(g, 3));
    OK(black_gpu_material_release(g, 2));
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("deferred compute image: binding, view retry and stale aliases OK");
}

// The first use of a depth image may be a descriptor, a face clear or a
// copy, with no preceding call to OMSetRenderTargets.
static void pending_depth11(uint32_t layers, uint32_t samples) {
    Gpu *g = open_gpu();
    const uint32_t side = 512, format = 39, face = layers - 1;
    if (!black_gpu_sampled_depth_supported11(g, format, side, side) ||
        (samples > 1 && !black_gpu_depth_samples11(g, format, samples))) {
        black_gpu_destroy(g);
        return;
    }
    struct Material *m = g->material;
    size_t initial = bytes;
    unsigned before = attempts;
    ceiling = bytes;
    OK(black_gpu_depth11(g, 0, side, side, format, 0x48, layers, samples));
    OK(black_gpu_depth_srv11(g, 1, 0));
    OK(black_gpu_depth11(g, 2, side, side, format, 0x48, layers, samples));
    OK(black_gpu_depth11(g, 3, side, side, format, 0x48, layers, samples));
    OK(black_gpu_depth_srv11(g, 4, 3));
    Resource *r = m->objects;
    size_t charge = r->pending_image11;
    uint64_t serial = r->serial;
    assert(charge && charge == r[1].pending_image11 && !r[1].view && !r->memory);
    assert(black_gpu_set_depth11(g, 0, layers, 0) == VK_ERROR_INITIALIZATION_FAILED);
    assert(black_gpu_copy_depth11(g, 0, 2, layers, 0, 1) == VK_ERROR_INITIALIZATION_FAILED);
    assert(!m->bytes && bytes == initial && attempts == before);
    ceiling = UINT64_MAX;
    m->limit = 3 * charge;
    uint32_t id = 1;
    uint32_t expected = samples > 1 ? MSAA_BASE11 + samples : layers == 6 ? CUBE_COMPARISON11 : COMPARISON11;
    Binding binding = {.number = 160, .layers = expected};
    DescriptorLayout *set;
    Descriptors *entry;
    OK(material_layout(g, &binding, 1, DRAW11, &set));
    deny_bind = 1;
    assert(descriptor_set(g, set, &id, 1, &entry) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    deny_bind = 0;
    assert(!m->bytes && !r->memory && r->serial == serial && !m->pin_count11);
    deny_view = 1;
    assert(descriptor_set(g, set, &id, 1, &entry) == VK_ERROR_OUT_OF_HOST_MEMORY);
    deny_view = 0;
    VkDeviceMemory memory = r->memory;
    assert(memory && m->bytes == charge && !r->view && !m->pin_count11);
    OK(descriptor_set(g, set, &id, 1, &entry));
    assert(r->memory == memory && m->bytes == charge && entry->sampled_depth11);
    assert(texture_view_ready(m, &r[1], expected) && !r->pending_image11 && !r[1].pending_image11);
    assert(!r[2].memory && !r[3].memory);
    OK(black_gpu_clear_depth11(g, 2, 1, 0.25f, 0, face));
    assert(r[2].memory && !r[3].memory && m->bytes == 2 * charge);
    OK(black_gpu_copy_depth11(g, 2, 3, face, face, 1));
    assert(r[3].memory && m->bytes == 3 * charge && !m->pin_count11);
    OK(restore_texture11(g, 4));
    assert(texture_view_ready(m, &r[4], expected));
    if (samples == 1) {
        assert(r[3].format == VK_FORMAT_D32_SFLOAT);
        transition_depth11(g, &r[3], VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
        VkBufferImageCopy copy = {.imageSubresource = {VK_IMAGE_ASPECT_DEPTH_BIT, 0, face, 1},
                                  .imageExtent = {8, 8, 1}};
        vkCmdCopyImageToBuffer(g->cmd, r[3].image, r[3].depth_layout, g->readback.buffer, 1, &copy);
        VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                                   .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                   .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT,
                             0, 1, &barrier, 0, NULL, 0, NULL);
    }
    OK(black_gpu_submit(g));
    OK(black_gpu_complete(g, 1));
    if (samples == 1)
        for (unsigned i = 0; i < 64; ++i)
            assert(((const float *)g->readback.mapped)[i] == 0.25f);
    printf("pending depth: layers=%u samples=%u charge=%zu descriptor retry, clear and copy OK\n",
           layers, samples, charge);
    black_gpu_destroy(g);
    assert(!bytes);
}

static void depth_charge(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    size_t baseline = m->bytes;
    for (uint32_t id = 0; id < DEPTH_FORMATS11; ++id) {
        uint32_t fmt = depth_formats11[id][1];
        if (!black_gpu_depth_supported11(g, fmt))
            continue;
        // Two depth formats may require the same physical allocation.
        // Include only images still in the cache in the expected total.
        OK(black_gpu_depth11(g, id, 512, 512, fmt, 0x40, 1, 1));
        Resource *r = &m->objects[id];
        VkMemoryRequirements req;
        vkGetImageMemoryRequirements(g->device, r->image, &req);
        size_t charge = 512 * 512 * 8;
        if (req.size < charge)
            charge = req.size;
        assert(r->pending_image11 == charge && !r->memory && !r->view);
        OK(black_gpu_set_depth11(g, id, 0, 0));
        assert(!r->pending_image11 && r->view && r->memory);
        size_t before = baseline;
        for (unsigned i = 0; i < m->cache[DEPTH_STENCIL].count; ++i)
            before += m->cache[DEPTH_STENCIL].objects[i].bytes;
        assert(m->bytes == before + charge && r->bytes == charge);
        VkImage handle = r->image;
        OK(black_gpu_material_release(g, id));
        OK(black_gpu_depth11(g, id, 512, 512, fmt, 0x40, 1, 1));
        assert(r->image == handle && m->bytes == before + charge);
        printf("depth format=%u allocation=%llu charge=%zu\n", fmt, (unsigned long long)req.size, charge);
        OK(black_gpu_material_release(g, id));
    }
    trim_images11(g, 0);
    assert(m->bytes == baseline);
    black_gpu_destroy(g);
    assert(!bytes);
}

// Distinct image lifetimes can use the same physical allocation, even when
// the new format needs different views. A pending release is never eligible.
static void alias_images(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { SIDE = 256, SIZE = SIDE * SIDE * 4 };
    const float rgba[4] = {1, 0, 1, 1};
    OK(black_gpu_attachment11(g, 0, SIDE, SIDE, 28, 1, 0));
    OK(black_gpu_clear_target11(g, 0, 28, 0, rgba));
    VkDeviceMemory memory = m->objects[0].memory;
    assert(memory && m->objects[0].reusable11);
    OK(black_gpu_material_release(g, 0));
    assert(m->retired_count == 1);
    ceiling = bytes;
    assert(black_gpu_attachment11(g, 0, SIDE, SIDE, 41, 1, 0) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!m->reused_images11 && !m->objects[0].serial);
    OK(black_gpu_submit(g));
    OK(black_gpu_complete(g, 1));
    attempts = 0;
    OK(black_gpu_attachment11(g, 0, SIDE, SIDE, 41, 1, 0));
    assert(m->objects[0].memory == memory && !attempts && m->reused_images11 == 1);
    assert(m->bytes == SIZE && !m->objects[0].initialized && !m->cache[SAMPLED_TEXTURE].count);
    ceiling = UINT64_MAX;
    // The first partial write cannot expose data from the old user.
    const uint32_t box[4] = {3, 4, 1, 1};
    float one = 1.0f;
    Pixels px = {.data = (const uint8_t *)&one, .size = 4, .pitch = 4};
    OK(black_gpu_pixels(g, 0, 0, 1, box, &px));
    OK(black_gpu_stage_buffer(g, 1, SIZE));
    StageCopy copy = {.src = 0, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    OK(black_gpu_stage_copy(g, 1, &copy, NULL));
    int pending = 0;
    float *out = malloc(SIZE);
    assert(out);
    OK(black_gpu_stage_read(g, 1, (uint8_t *)out, SIZE, 1, &pending));
    for (unsigned i = 0; i < SIDE * SIDE; ++i)
        assert(out[i] == (i == 4 * SIDE + 3 ? 1.0f : 0.0f));
    free(out);
    OK(black_gpu_material_release(g, 0));
    deny_bind = 1;
    attempts = 0;
    assert(black_gpu_attachment11(g, 0, SIDE, SIDE, 28, 1, 0) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!attempts && !m->objects[0].serial && !m->cache[SAMPLED_TEXTURE].count);
    deny_bind = 0;
    OK(black_gpu_attachment11(g, 0, SIDE, SIDE, 28, 1, 0));
    assert(attempts == 1);
    const unsigned changes = 100;
    const size_t stable = m->bytes;
    for (unsigned i = 0; i < changes; ++i) {
        OK(black_gpu_material_release(g, 0));
        OK(black_gpu_attachment11(g, 0, SIDE, SIDE, i % 2 ? 28 : 41, 1, 0));
    }
    assert(attempts == 1 && m->bytes == stable);
    printf("cross-format image reuse=%u allocations=%u bytes=%zu OK\n", changes, attempts, m->bytes);
    OK(black_gpu_material_release(g, 0));
    // A dedicated allocation can neither donate to another image nor receive one.
    only_image = 1;
    OK(black_gpu_attachment11(g, 0, SIDE, SIDE, 41, 1, 0));
    assert(!m->objects[0].reusable11 && attempts == 2);
    OK(black_gpu_material_release(g, 0));
    only_image = 0;
    OK(black_gpu_attachment11(g, 0, SIDE, SIDE, 28, 1, 0));
    OK(black_gpu_attachment11(g, 2, SIDE, SIDE, 26, 1, 0));
    assert(attempts == 3);
    black_gpu_destroy(g);
    assert(!bytes);
}

static void three_heaps(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    heaps = 3;
    unsigned hs[6] = {0, 1, 2, 1, 0, 2};
    VkImage images[6];
    for (unsigned i = 0; i < 6; i++) {
        heap = hs[i];
        OK(black_gpu_texture(g, i, 64 * (i + 1), 64, 28, 1, 1, 0, 0));
        images[i] = m->objects[i].image;
        assert(m->objects[i].heap11 == heap);
    }
    for (unsigned i = 0; i < 6; i++)
        OK(black_gpu_material_release(g, i));
    assert(m->cache[SAMPLED_TEXTURE].count == 6);
    attempts = binds = 0;
    heap = 1;
    ceiling = bytes;
    OK(black_gpu_texture(g, 0, 8, 8, 28, 1, 1, 0, 0));
    assert(attempts == 2 && binds == 1 && m->cache[SAMPLED_TEXTURE].count == 4);
    assert(m->oom_heap11 == 1 && m->reclaimed11 == 6 * 64 * 64 * 4);
    printf("heaps=3 selected_heap=1 candidates=6 reclaimed=%zu preserved=4\n", m->reclaimed11);
    for (unsigned i = 0; i < 6; i++) {
        heap = hs[i];
        if (heap == 1)
            continue;
        OK(black_gpu_texture(g, 1, 64 * (i + 1), 64, 28, 1, 1, 0, 0));
        assert(m->objects[1].image == images[i] && m->objects[1].heap11 == heap && attempts == 2);
        OK(black_gpu_material_release(g, 1));
    }
    heaps = heap = 0;
    ceiling = UINT64_MAX;
    black_gpu_destroy(g);
    assert(!bytes);
}
static void negatives(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    forced = -2;
    attempts = 0;
    assert(black_gpu_texture(g, 0, 128, 128, 28, 1, 1, 0, 0) == -2);
    assert(attempts == 1 && !m->objects[0].serial && !m->bytes);
    forced = 0;
    OK(black_gpu_texture(g, 0, 128, 128, 28, 1, 1, 0, 0));
    OK(black_gpu_material_release(g, 0));
    attempts = 0;
    forced = VK_ERROR_OUT_OF_HOST_MEMORY;
    assert(black_gpu_texture(g, 0, 64, 64, 28, 1, 1, 0, 0) == VK_ERROR_OUT_OF_HOST_MEMORY);
    assert(attempts == 1 && m->cache[SAMPLED_TEXTURE].count == 1 && !m->objects[0].serial);
    forced = 0;
    deny_bind = 1;
    attempts = binds = 0;
    assert(black_gpu_texture(g, 0, 64, 64, 28, 1, 1, 0, 0) == -2);
    assert(attempts == 1 && binds == 1 && m->cache[SAMPLED_TEXTURE].count == 1 && !m->objects[0].serial);
    deny_bind = 0;
    heaps = 3;
    heap = 2;
    forced = -2;
    attempts = 0;
    assert(black_gpu_texture(g, 0, 64, 64, 28, 1, 1, 0, 0) == -2);
    assert(attempts == 1 && m->cache[SAMPLED_TEXTURE].count == 1 && m->oom_heap11 == 2);
    heaps = 0;
    heap = 0;
    attempts = 0;
    assert(black_gpu_texture(g, 0, 64, 64, 28, 1, 1, 0, 0) == -2);
    assert(attempts == 2 && !m->cache[SAMPLED_TEXTURE].count && !m->bytes && !m->objects[0].serial);
    char detail[384] = {0};
    assert(!black_gpu_material_pressure11(g, detail, sizeof(detail)));
    assert(strstr(detail, "cause=driver") && strstr(detail, "image_oom_heap=0 reclaimed=65536"));
    puts(detail);
    attempts = 0;
    assert(black_gpu_texture(g, 0, 4096, 4096, 28, 1, 5, 0, 0) == -2);
    assert(!attempts && m->oom_heap11 == -1 && !m->reclaimed11);
    forced = 0;
    OK(black_gpu_texture(g, 0, 64, 64, 28, 1, 1, 0, 0));
    black_gpu_destroy(g);
    assert(!bytes);
}
// Every object takes the number that the previous one failed to get.
static void abandoned(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    const uint32_t wrap[3] = {1, 1, 1};
    for (int fail = 1; fail >= 0; --fail) {
        const size_t used = m->bytes;
        forced = fail ? VK_ERROR_OUT_OF_DEVICE_MEMORY : 0;
        assert((black_gpu_uniform(g, 0, 65536) != VK_SUCCESS) == fail);
        assert((black_gpu_stage_buffer(g, 1 - fail, 1 << 20) != VK_SUCCESS) == fail);
        assert((black_gpu_structured11(g, fail ? 0 : 2, 1 << 20, 16, 8) != VK_SUCCESS) == fail);
        forced = 0;
        deny_view = deny_sampler = fail;
        assert((black_gpu_sampler(g, fail ? 0 : 3, 0, wrap, 0, 0, 0, 1, 0) != VK_SUCCESS) == fail);
        assert((black_gpu_texture(g, fail ? 0 : 4, 64, 64, 28, 2, 1, 0, 0) != VK_SUCCESS) == fail);
        assert((black_gpu_attachment11(g, fail ? 0 : 5, 64, 64, 28, 2, 0) != VK_SUCCESS) == fail);
        assert(!fail || (!m->objects[0].serial && m->bytes == used));
        deny_view = deny_sampler = 0;
    }
    // Views of one level, of a texture and of a render target.
    for (uint32_t source = 4; source < 6; ++source) {
        for (int fail = 1; fail >= 0; --fail) {
            deny_view = fail;
            int rc = source == 4 ? black_gpu_mip_view(g, 6, 4, 1, 1, 0, 1, VIEW_2D, 28)
                                 : black_gpu_attachment_srv11(g, 7, 5, 28, 1, 1);
            assert((rc != VK_SUCCESS) == fail);
            assert(!fail || !m->objects[source + 2].serial);
        }
    }
    black_gpu_destroy(g);
    assert(!bytes);
}

// A burst of medium transfers can use a gap in an existing small
// mapped pool. The reverse would let a tiny buffer pin a large pool.
static void mapped_gaps12(void) {
    Gpu *g = open_gpu();
    const uint32_t mib = 1u << 20;
    Heap12 *small, *medium, *more, *tail;
    OK(black_heap_create12(g, UPLOAD12, mib, 0, &small));
    assert(g->pool_bytes12 == 16 * mib);
    memset(small->storage.mapped, 0x67, mib);
    OK(black_heap_create12(g, READBACK12, 9 * mib, 0, &medium));
    fprintf(stderr, "mixed mapped pools=%u bytes=%llu\n", (unsigned)g->pool_count12,
            (unsigned long long)g->pool_bytes12);
    assert(medium->pool == small->pool && medium->offset >= mib);
    assert(g->pool_count12 == 1 && g->pool_bytes12 == 16 * mib);
    for (size_t i = 0; i < mib; ++i)
        assert(((uint8_t *)small->storage.mapped)[i] == 0x67);
    OK(black_heap_create12(g, UPLOAD12, 9 * mib, 0, &more));
    assert(more->pool != small->pool && g->pool_bytes12 == 80 * mib);
    black_heap_release12(g, medium);
    black_heap_release12(g, small);
    OK(black_heap_create12(g, READBACK12, mib, 0, &tail));
    assert(tail->pool != more->pool);
    black_heap_release12(g, more);
    assert(g->pool_bytes12 == 16 * mib);
    black_heap_release12(g, tail);
    black_gpu_destroy(g);
    assert(!bytes);
}

static void buffer_pool12(void) {
    Gpu *g = open_gpu();
    const unsigned page = 65536;
    const uint64_t initial = g->allocation_count;
    g->adapter->max_allocation_size = 4 * page;
    g->adapter->limits.maxMemoryAllocationCount = initial + 2;
    Heap12 *h[4], *upload, *readback, *extra;
    attempts = 0;
    assert(black_heap_create12(g, DEFAULT12, 5 * page, 0, &extra) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    for (unsigned i = 0; i < 4; ++i)
        OK(black_heap_create12(g, DEFAULT12, page, 0, &h[i]));
    OK(black_heap_create12(g, UPLOAD12, page, 0, &upload));
    OK(black_heap_create12(g, READBACK12, page, 0, &readback));
    assert(attempts == 2 && g->pool_count12 == 2 && g->pool_bytes12 == 8 * page);
    Surface12 *image;
    assert(create_image12(g, 3, 32, 32, 1, 1, 28, 0, 1, &image) == VK_ERROR_TOO_MANY_OBJECTS);
    const uint32_t value = 0xd312b00f;
    OK(black_heap_copy12(g, h[1], 16, upload, 8, sizeof(value), &value));
    OK(black_heap_copy12(g, readback, 0, h[1], 16, sizeof(value), NULL));
    black_heap_release12(g, h[1]);
    assert(black_heap_create12(g, DEFAULT12, page, 0, &extra) == VK_ERROR_TOO_MANY_OBJECTS);
    // An untouched range is reusable before submit. The range read by the
    // copy stays pinned until its own fence, even without a presentation.
    black_heap_release12(g, h[2]);
    OK(black_heap_create12(g, DEFAULT12, page, 0, &h[2]));
    assert(attempts == 2 && h[2]->offset == 2 * page);
    OK(black_gpu_submit12(g, 0));
    OK(submission_status(g, 1));
    OK(black_heap_create12(g, DEFAULT12, page, 0, &h[1]));
    assert(g->pending && !g->retired_heaps12 && h[1]->offset == page);
    OK(black_gpu_complete(g, 1));
    assert(!memcmp(readback->storage.mapped, &value, sizeof(value)));
    for (unsigned i = 0; i < 4; ++i)
        black_heap_release12(g, h[i]);
    black_heap_release12(g, upload);
    black_heap_release12(g, readback);
    assert(g->allocation_count == initial && !g->pool_bytes12 && !g->pool_count12);
    // A full-size block can fail while its first buffer still fits.
    ceiling = bytes + page;
    OK(black_heap_create12(g, DEFAULT12, page, 0, &extra));
    assert(g->pool_bytes12 == page);
    black_heap_release12(g, extra);
    ceiling = UINT64_MAX;
    black_gpu_destroy(g);
    assert(!bytes);
}

// Check both ends of the Adreno/host intersection without allocating a giant
// resource or passing an intentionally invalid shader to the Vulkan driver.
static void adreno_profile(void) {
    assert(black_adreno_profile());
    Gpu *g = open_gpu();
    Adapter *a = g->adapter;
    assert(a->max_allocation_size && a->max_allocation_size <= (1ull << 30));
    assert(a->info.shared + a->info.dedicated <= 11763838976ull);
    assert(a->limits.maxImageDimension3D <= 2048 && a->limits.minStorageBufferOffsetAlignment >= 64);
    assert(a->limits.maxComputeSharedMemorySize <= 32768);
    assert(!(a->limits.framebufferColorSampleCounts & VK_SAMPLE_COUNT_8_BIT));
    VkImageFormatProperties props;
    OK(black_image_properties(g->physical, VK_FORMAT_R8G8B8A8_UNORM, VK_IMAGE_TYPE_2D,
       VK_IMAGE_TILING_OPTIMAL, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, 0, &props));
    assert(props.maxArrayLayers <= 2048 && !(props.sampleCounts & VK_SAMPLE_COUNT_8_BIT));
    VkFormatProperties rgb = black_adreno_format(VK_FORMAT_R32G32B32_SFLOAT);
    assert(!rgb.optimalTilingFeatures && (rgb.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT));
    assert(!black_adreno_format(VK_FORMAT_R10X6_UNORM_PACK16).optimalTilingFeatures);

    // Host limits may be lower. Isolate just the measured profile for these
    // boundary tests, then restore the actual adapter before teardown.
    VkPhysicalDeviceLimits saved = a->limits;
    a->limits.maxComputeSharedMemorySize = 65536;
    a->limits.maxComputeWorkGroupInvocations = 2048;
    a->limits.maxComputeWorkGroupSize[0] = 2048;
    a->limits.maxComputeWorkGroupSize[1] = 2;
    a->limits.maxTessellationPatchSize = 64;
    a->limits.maxDescriptorSetSampledImages = UINT32_MAX;
    a->limits.maxPerStageDescriptorSampledImages = 32;
    a->limits.maxPerStageResources = 64;
    black_profile_limits(&a->limits);
    assert(a->limits.maxTessellationPatchSize == 32);
    assert(a->limits.maxDescriptorSetSampledImages == 16777216);
    assert(a->limits.maxPerStageDescriptorSampledImages == 32);
    assert(a->limits.maxComputeWorkGroupSize[1] == 2);
    TileLayout targets;
    VkRenderPass pass;
    Graphics12 patch = {.count = 1, .formats = {28}, .samples = 1, .points = 33};
    assert(create_targets12(g, &patch, &targets, &pass) == VK_ERROR_FEATURE_NOT_PRESENT);
    uint32_t local[] = {0x07230203, 0, 0, 2, 0, 6 << 16 | 16, 1, 17, 512, 1, 1};
    assert(compute_local_size(g, local, sizeof(local)));
    local[9] = 2;
    assert(compute_local_size(g, local, sizeof(local)));
    local[8] = 513;
    assert(!compute_local_size(g, local, sizeof(local)));
    local[8] = 1;
    local[9] = 3;
    assert(!compute_local_size(g, local, sizeof(local)));

    // Workgroup pointer to an array of uint32, one variable per allocation.
    uint32_t shared[] = {0x07230203, 0, 0, 7, 0,
        4 << 16 | 21, 1, 32, 0, 4 << 16 | 43, 1, 2, 4096,
        4 << 16 | 28, 3, 1, 2, 4 << 16 | 32, 4, 4, 3,
        4 << 16 | 59, 4, 5, 4, 4 << 16 | 59, 4, 6, 4};
    VkShaderModuleCreateInfo info = {.codeSize = sizeof(shared), .pCode = shared};
    assert(black_profile_shader(&a->limits, &info, g->preserve32));
    ++shared[12];
    assert(!black_profile_shader(&a->limits, &info, g->preserve32));
    shared[12] = UINT32_MAX;
    assert(!black_profile_shader(&a->limits, &info, g->preserve32));
    uint32_t modes[] = {0x07230203, 0, 0, 2, 0, 4 << 16 | 16, 1, 4460, 32};
    info.codeSize = sizeof(modes);
    info.pCode = modes;
    assert(black_profile_shader(&a->limits, &info, g->preserve32));
    modes[7] = 4459;
    assert(!black_profile_shader(&a->limits, &info, g->preserve32));
    modes[7] = 35;
    assert(!black_profile_shader(&a->limits, &info, g->preserve32));
    modes[8] = 64;
    assert(black_profile_shader(&a->limits, &info, g->preserve32));
    a->limits.maxFragmentInputComponents = 112;
    uint32_t varying[] = {0x07230203, 0, 0, 4, 0, 5 << 16 | 15, 4, 1, 0, 3,
        4 << 16 | 71, 3, 30, 27, 4 << 16 | 59, 2, 3, 1};
    info.codeSize = sizeof(varying);
    info.pCode = varying;
    assert(black_profile_shader(&a->limits, &info, g->preserve32));
    ++varying[13];
    assert(!black_profile_shader(&a->limits, &info, g->preserve32));
    Layout12 *p = calloc(1, sizeof(*p) + 2 * sizeof(Slot12));
    assert(p);
    uint32_t capacity[] = {16, 16};
    p->capacity = capacity;
    p->count = 2;
    p->slots[0].type = VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE;
    p->slots[1].type = VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER;
    assert(descriptors_fit12(g, p, 0));
    ++capacity[1];
    assert(!descriptors_fit12(g, p, 0));
    p->slots[1].stage = 1;
    assert(descriptors_fit12(g, p, 0));
    a->limits.maxDescriptorSetSampledImages = 32;
    assert(!descriptors_fit12(g, p, 0));

    // The layout reserves a large, partially bound array of pixel SRVs.
    // Its unused entries are not output resources for this draw.
    VkPhysicalDeviceDescriptorIndexingProperties indexed = g->indexed_limits12;
    g->indexed_limits12.maxDescriptorSetUpdateAfterBindStorageBuffers = 65536;
    g->indexed_limits12.maxPerStageDescriptorUpdateAfterBindStorageBuffers = 65536;
    g->indexed_limits12.maxPerStageUpdateAfterBindResources = 65536;
    a->limits.maxFragmentCombinedOutputResources = 8;
    p->count = 1;
    p->slots[0].type = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;
    p->slots[0].count = UINT32_MAX;
    capacity[0] = 65536;
    assert(descriptors_fit12(g, p, 1) && !p->outputs);
    // A pipeline adds its colors to these.
    p->slots[0].count = capacity[0] = 8;
    assert(descriptors_fit12(g, p, 1) && p->outputs == 8);
    p->slots[0].count = ++capacity[0];
    assert(!descriptors_fit12(g, p, 1));
    g->indexed_limits12 = indexed;
    free(p);
    a->limits = saved;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("Adreno profile: formats, heaps, patch, local size, shared storage and bindings OK");
}

static void age_images(Gpu *g) {
    for (int i = 0; i <= 8; ++i) {
        OK(begin(g));
        OK(black_gpu_submit(g));
        OK(black_gpu_complete(g, 1));
    }
}

// Replace only the middle level of a cold texture. Cover a combined
// upload packet and the separate per-level snapshots of a render target.
static void cold_overwrite(unsigned mode) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    size_t prior = m->bytes = 1536u << 20;
    m->limit = prior + (32u << 20);
    enum { side = 512, size = side * side * 4, mid = size / 4, total = size + mid + mid / 4 };
    uint8_t *data = malloc(total), *out = malloc(size);
    assert(data && out);
    Pixels px[3];
    size_t pos = 0;
    for (unsigned i = 0; i < 3; ++i) {
        size_t n = size >> (2 * i);
        px[i] = (Pixels){.data = data + pos, .size = n, .pitch = (side * 4) >> i};
        for (size_t j = 0; j < n; ++j)
            data[pos + j] = (uint8_t)(37 * i + j % 197);
        pos += n;
    }
    if (mode == 3)
        OK(black_gpu_attachment11(g, 0, side, side, 28, 3, 0));
    else
        OK(black_gpu_texture(g, 0, side, side, 28, 3, 1, 0, 0));
    OK(black_gpu_pixels(g, 0, 0, 3, NULL, px));
    if (mode == 3) {
        age_images(g);
        OK(relieve_images11(g, 1, UINT32_MAX));
        assert(m->evictions11 == 1);
    }
    Resource *r = &m->objects[0];
    assert(r->packed11);
    uint64_t generation = r->serial;
    if (!mode) {
        // Replacing the entire packet can remain cold even with no space
        // for a device allocation.
        data[32] ^= 0x25;
        ceiling = bytes;
        OK(black_gpu_pixels(g, 0, 0, 3, NULL, px));
        ceiling = UINT64_MAX;
        assert(r->packed11 && !r->memory && !m->uploads && m->overwritten11 == total);
    }
    for (size_t j = 0; j < mid; ++j)
        data[size + j] = j % 4 == 1 || j % 4 == 3 ? 255 : 0;
    const float green[] = {0, 1, 0, 1};
    const uint32_t box[] = {0, 0, side / 2, side / 2};
    if (mode == 2) {
        OK(black_gpu_texture(g, 1, side / 2, side / 2, 28, 1, 1, 0, 0));
        OK(black_gpu_pixels(g, 1, 0, 1, NULL, px + 1));
    } else {
        OK(black_gpu_stage_buffer(g, 1, mid));
        memcpy(m->objects[1].uniform.mapped, data + size, mid);
        m->objects[1].initialized = 1;
    }
    PackedLayer11 *old = r->packed11;
    size_t before = m->bytes;
    if (mode == 3)
        assert(black_gpu_clear_target11(g, 0, 28, 3, green) == VK_ERROR_INITIALIZATION_FAILED);
    else {
        Pixels invalid = px[1];
        --invalid.size;
        assert(black_gpu_pixels(g, 0, 1, 1, box, &invalid) == VK_ERROR_INITIALIZATION_FAILED);
    }
    assert(m->bytes == before && r->packed11 == old);
    // Simulate failure after writing both neighboring levels, while the
    // replacement still owns commands and no retirement slots exist.
    if (mode == 0) {
        Restore11 tx;
        OK(begin_restore11(g, 0, &tx, 1, 1));
        assert(in_flight(g, r->referenced) && !m->retired_capacity && tx.omitted == mid);
        assert(finish_restore11(g, 0, &tx, VK_ERROR_OUT_OF_DEVICE_MEMORY) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
        assert(r->packed11 == old && r->serial == generation && !m->retired_count && !g->pending);
        ResourceCache *pool = &m->cache[SAMPLED_TEXTURE];
        while (pool->count)
            destroy_resource(g, &pool->objects[--pool->count]);
        before = m->bytes;
    }
    for (int fail = 1; fail >= 0; --fail) {
        deny_bind = fail;
        int rc;
        if (mode == 3)
            rc = black_gpu_clear_target11(g, 0, 28, 1, green);
        else if (mode == 2) {
            TextureCopy copy = {.src = 1, .dst = 0, .dst_mip = 1, .levels = 1, .layers = 1,
                                .width = side / 2, .height = side / 2, .dst_width = side / 2,
                                .dst_height = side / 2};
            rc = black_gpu_copy_texture11(g, &copy);
        } else if (mode == 1) {
            StageCopy copy = {.src = 1, .level = 1, .width = side / 2, .height = side / 2,
                              .pitch = side * 2};
            rc = black_gpu_stage_upload11(g, 0, &copy);
        } else
            rc = black_gpu_pixels(g, 0, 1, 1, box, px + 1);
        assert(rc == (fail ? VK_ERROR_OUT_OF_DEVICE_MEMORY : VK_SUCCESS));
        assert(!m->pin_count11 && r->serial == generation);
        if (fail)
            assert(r->packed11 == old && !r->memory && m->bytes == before);
    }
    assert(m->overwritten11 == mid + (mode ? 0 : total) && !r->packed11 && r->memory);
    OK(black_gpu_stage_buffer(g, 2, size));
    for (unsigned i = 0; i < 3; ++i) {
        StageCopy read = {.src = 0, .level = i, .width = side >> i, .height = side >> i, .pitch = px[i].pitch};
        int pending;
        OK(black_gpu_stage_copy(g, 2, &read, NULL));
        OK(black_gpu_stage_read(g, 2, out, size, 1, &pending));
        assert(!pending && !memcmp(out, px[i].data, px[i].size));
    }
    m->bytes -= prior;
    free(out);
    free(data);
    black_gpu_destroy(g);
    assert(!bytes);
    printf("replacement mode=%u: full level, adjacent levels, rejected input and retry OK\n", mode);
}

// A budget denial can be resolved by paging out a completed target. Neither
// an old descriptor nor memory left over from a failed restore may be used.
static void residency_target(int storage) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { side = 1024, size = side * side * 4 };
    size_t prior = m->bytes = 1536u << 20;
    m->limit = prior + (32u << 20);
    OK(black_gpu_attachment11(g, 0, side, side, 28, 1, storage));
    OK(black_gpu_attachment_srv11(g, 1, 0, 28, 0, 1));
    const float red[] = {1, 0, 0, 1};
    OK(black_gpu_clear_target11(g, 0, 28, 0, red));
    // Materialize through a partial write. All other pixels must keep
    // the deferred color, and a later eviction must snapshot the edit.
    const uint8_t green[4] = {0, 255, 0, 255};
    Pixels patch = {.data = green, .size = 4, .pitch = 4};
    OK(black_gpu_pixels(g, 0, 0, 1, (uint32_t[]){13, 0, 1, 1}, &patch));
    assert(!m->objects[0].attachment->plain11);
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    assert(!idle_image11(g, 0));
    age_images(g);
    assert(idle_image11(g, 0));
    OK(black_gpu_set_target11(g, 0, 28, 0));
    assert(!idle_image11(g, 0));
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    Binding binding = {.number = 0, .layers = 1};
    DescriptorLayout *set;
    OK(material_layout(g, &binding, 1, DRAW11, &set));
    uint32_t view = 1;
    m->active = set;
    OK(black_gpu_bind(g, &view, 1));
    assert(!idle_image11(g, 0));
    Descriptors *old = m->bound;
    m->bound = NULL;
    uint64_t original = m->objects[0].serial;
    assert(idle_image11(g, 0));
    // Return the upload page for the single-pixel change before measuring
    // failure to allocate a snapshot. The image alone should remain.
    m->limit = prior + size;
    OK(reserve_bytes(g, 0));
    assert(m->bytes == m->limit && !m->uploads);
    size_t before = bytes;
    ceiling = before;
    assert(black_gpu_stage_buffer(g, 2, size / 2) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(m->objects[0].serial == original && bytes == before && !m->evictions11);
    ceiling = UINT64_MAX;
    OK(black_gpu_stage_buffer(g, 2, size / 2));
    Resource *r = &m->objects[0];
    assert(m->evictions11 == 1 && m->evicted_bytes11 == size - r->bytes && r->bytes < 256);
    assert(r->serial > original && r->packed11 && !r->image && !r->memory && !r->attachment);
    assert(m->objects[1].pending_image11 && !m->objects[1].view);
    assert(m->bytes == prior + size / 2 + r->bytes && bytes < before);
    OK(black_gpu_attachment_srv11(g, 3, 0, 28, 0, 1));
    m->limit += 32u << 20;
    deny_bind = 1;
    assert(black_gpu_bind(g, &view, 1) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    deny_bind = 0;
    assert(r->packed11 && !m->pin_count11 && !m->restores11 && !r->memory);
    OK(black_gpu_bind(g, &view, 1));
    assert(m->restores11 == 1 && m->bound != old && m->bound->serial >= r->serial);
    assert(r->attachment && r->attachment->view && !r->packed11 && r->memory);
    view = 3;
    OK(black_gpu_bind(g, &view, 1));
    assert(m->objects[1].view == m->objects[3].view && texture_view_ready(m, &m->objects[3], 1));
    uint8_t blue[] = {0, 0, 255, 255};
    Pixels pixel = {.data = blue, .size = sizeof(blue), .pitch = sizeof(blue)};
    OK(black_gpu_pixels(g, 0, 0, 1, (uint32_t[]){0, 700, 1, 1}, &pixel));
    OK(black_gpu_stage_buffer(g, 4, size));
    StageCopy read = {.src = 0, .width = side, .height = side, .pitch = side * 4};
    OK(black_gpu_stage_copy(g, 4, &read, NULL));
    int pending;
    uint32_t *out = malloc(size);
    assert(out);
    OK(black_gpu_stage_read(g, 4, (uint8_t *)out, size, 1, &pending));
    assert(!pending);
    for (unsigned i = 0; i < size / 4; ++i)
        assert(out[i] == (i == 700 * side ? 0xffff0000u : i == 13 ? 0xff00ff00u : 0xff0000ffu));
    free(out);
    printf("target residency storage=%d before=%d saved=%" PRIu64 " restored=%" PRIu64 " OK\n",
           storage, size, m->evicted_bytes11, m->restores11);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

static void cached_readback11(void) {
    Gpu *g = open_gpu();
    VkMemoryRequirements req = {.size = 4096, .memoryTypeBits = 7};
    VkDeviceMemory memory;
    mock_host_types = 1;
    OK(host_memory_for(g, req, &memory, 0, __func__));
    assert(chosen_type == 0);
    free_device_memory(g, memory);
    OK(host_memory_for(g, req, &memory, 1, __func__));
    assert(chosen_type == 1);
    free_device_memory(g, memory);
    cached_denied = 1;
    attempts = 0;
    OK(host_memory_for(g, req, &memory, 1, __func__));
    assert(attempts == 2 && chosen_type == 0);
    free_device_memory(g, memory);
    req.memoryTypeBits = 6;
    assert(host_memory_for(g, req, &memory, 1, __func__) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(attempts == 3 && chosen_type == 1);
    req.memoryTypeBits = 5;
    OK(host_memory_for(g, req, &memory, 1, __func__));
    assert(chosen_type == 0);
    free_device_memory(g, memory);
    mock_host_types = cached_denied = 0;
    black_gpu_destroy(g);
    assert(!bytes);
    puts("readback cache preference, coherent fallback and upload policy OK");
}

// Read back non-uniform content across transfer bands and holes in the
// layer/mip mask. A snapshot must not define untouched subresources.
static void residency_levels(uint32_t format, uint32_t depth) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    m->limit = 64u << 20;
    uint32_t width = depth ? 253 : 512, height = depth ? 158 : 512, layers = depth ? 1 : 9;
    uint32_t planes = depth ? depth : 1;
    uint32_t pitch = width * black_gpu_load_layout11(g, format).bytes;
    uint32_t size = pitch * height * planes;
    assert(pitch);
    uint8_t *src = malloc(size), *dst = malloc(size);
    assert(src && dst);
    for (uint32_t i = 0; i < size; ++i)
        src[i] = (uint8_t)((i / pitch) * 17 + (i % pitch > pitch / 2));
    if (depth)
        OK(black_gpu_volume11(g, 0, width, height, depth, format, 3, 0));
    else
        OK(black_gpu_texture(g, 0, width, height, format, 3, layers, 0, 0));
    uint32_t base = 3 * (layers - 1);
    Pixels data = {.data = src, .size = size, .pitch = pitch};
    OK(black_gpu_pixels(g, 0, base, 1, NULL, &data));
    OK(black_gpu_pixels(g, 0, base + 2, 1, NULL, &data));
    OK(black_gpu_mip_view(g, 1, 0, 0, 1, layers - 1, 1, depth ? VIEW_3D : VIEW_ARRAY, format));
    age_images(g);
    Resource *r = &m->objects[0];
    assert(uploaded_mask(r, layers - 1) == 5);
    size_t old = r->bytes;
    OK(relieve_images11(g, 1, UINT32_MAX));
    assert(m->evictions11 == 1 && r->packed11 && r->bytes < old && !r->memory);
    OK(restore_texture11(g, 1));
    assert(m->restores11 == 1 && !r->packed11 && r->memory && r->bytes == old);
    assert(m->objects[1].view && m->objects[1].range.binding == (depth ? UINT32_MAX - 1 : UINT32_MAX));
    for (uint32_t i = 0; i < layers; ++i)
        assert(uploaded_mask(r, i) == (i == layers - 1 ? 5u : 0u));
    OK(black_gpu_stage_buffer(g, 2, size));
    StageCopy read = {.src = 0, .level = base, .width = width, .height = height, .pitch = pitch};
    OK(black_gpu_stage_copy(g, 2, &read, NULL));
    int pending;
    OK(black_gpu_stage_read(g, 2, dst, size, 1, &pending));
    assert(!pending && !memcmp(src, dst, size));
    printf("level residency format=%u depth=%u layers=%u saved=%" PRIu64 " OK\n",
           format, depth, layers, m->evicted_bytes11);
    free(dst);
    free(src);
    black_gpu_destroy(g);
    assert(!bytes);
}

static void shared_snapshots11(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { side = 512, size = side * side * 4 };
    uint8_t *data = malloc(size), *out = malloc(size);
    assert(data && out);
    for (unsigned i = 0; i < size; ++i)
        data[i] = i % 233;
    // Two exact matches. One other target differs by one byte on level
    // one, another on level zero. Equal later mips must keep their owners.
    for (unsigned id = 0; id < 4; ++id) {
        OK(black_gpu_attachment11(g, id, side, side, 28, 3, 0));
        for (unsigned i = 0; i < 3; ++i) {
            Pixels p = {.data = data, .size = size >> (2 * i), .pitch = side * 4 >> i};
            data[39] = 39 + ((id == 2 && i == 1) || (id == 3 && i == 0));
            OK(black_gpu_pixels(g, id, i, 1, NULL, &p));
        }
    }
    age_images(g);
    size_t before = m->bytes, live = 0;
    for (unsigned i = 0; i < 4; ++i)
        live += m->objects[i].bytes;
    OK(relieve_images11(g, 1, UINT32_MAX));
    Resource *r = m->objects;
    assert(m->evictions11 == 4 && r[0].packed11 && r[0].packed11 == r[1].packed11);
    PackedLayer11 *head = r[0].packed11, *first = head->previous->previous;
    assert(head->refs == 2 && first->refs == 2);
    assert(r[2].packed11 != head && r[2].packed11->previous->previous == first);
    assert(r[3].packed11 != head && r[3].packed11->previous->previous != first);
    size_t shared = r[0].bytes + sizeof(*first) + first->length;
    size_t charge = r[0].bytes + r[1].bytes + r[2].bytes + r[3].bytes - shared;
    assert(m->packed_shared11 == shared && m->bytes == before - live + charge);
    assert(m->evicted_bytes11 == live - charge);
    // Restoring and changing a shared image must leave its peers intact.
    OK(black_gpu_clear_target11(g, 1, 28, 1, (float[]){0, 1, 0, 1}));
    assert(head->refs == 1 && !r[1].packed11 && m->packed_shared11 == sizeof(*first) + first->length);
    OK(black_gpu_stage_buffer(g, 4, size));
    for (unsigned id = 0; id < 4; ++id) {
        OK(restore_texture11(g, id));
        for (unsigned i = 0; i < 3; ++i) {
            StageCopy read = {.src = id, .level = i, .width = side >> i, .height = side >> i, .pitch = side * 4 >> i};
            int pending;
            OK(black_gpu_stage_copy(g, 4, &read, NULL));
            OK(black_gpu_stage_read(g, 4, out, size, 1, &pending));
            assert(!pending);
            data[39] = 39 + ((id == 2 && i == 1) || (id == 3 && i == 0));
            if (id == 1 && i == 1) {
                for (unsigned j = 0; j < size / 4; ++j)
                    assert(out[j] == (j % 2 ? 255 : 0));
            } else
                assert(!memcmp(data, out, size >> (i * 2)));
        }
    }
    assert(!m->packed_shared11);
    for (unsigned i = 0; i < PACKED_SLOTS11; ++i)
        assert(!m->packed_index11[i]);
    free(data);
    free(out);
    black_gpu_destroy(g);
    assert(!bytes);
    printf("shared snapshots: logical=%zu shared=%zu unique=%zu independent restore OK\n", charge + shared, shared, charge);
}

// Cross the region-count boundary in a single buffer. Leave a different
// hole in each layer, including holes at either end of the mip chain.
static void residency_batch11(int cube) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    uint32_t width = cube ? 512 : 525, height = cube ? 512 : 493, layers = cube ? 6 : 4;
    uint32_t dim = cube ? 4 : 1, block = cube ? 8 : 1;
    enum { levels = 10 };
    OK(black_gpu_texture(g, 0, width, height, cube ? 71 : 61, levels, layers, cube, 0));
    Resource *r = &m->objects[0];
    uint8_t *data = malloc(packed_span11(r, 0, 1));
    assert(data);
    size_t total = 0;
    for (uint32_t i = 0; i < layers * levels; ++i) {
        if (i % levels == (i / levels * 3) % levels)
            continue;
        size_t bytes = packed_span11(r, i, 1);
        total += bytes;
        memset(data, 1 + i, bytes);
        Pixels p = {.data = data, .size = bytes, .pitch = blocks(mip_size(width, i % levels), dim) * block};
        OK(pixels11(g, 0, i, 1, NULL, &p, NULL, NORMAL_UPLOAD11));
    }
    age_images(g);
    Spill11 s = {0};
    Resource cold;
    OK(open_spill11(g, &s, r));
    ceiling = bytes;
    OK(grow_spill11(g, &s));
    ceiling = UINT64_MAX;
    assert(s.buffer.size == (2u << 20) && total < s.buffer.size);
    OK(save_image11(g, &s, r, &cold));
    assert(s.reads == 2 && s.bytes == total && s.next == s.count);
    uint64_t seen = 0;
    for (PackedLayer11 *p = cold.packed11; p; p = p->previous) {
        uint32_t i = p->base;
        assert(i < levels * layers && p->count == 1 && !(seen & (UINT64_C(1) << i)));
        assert(i % levels != (i / levels * 3) % levels);
        seen |= UINT64_C(1) << i;
        PackedRead11 read = {.src = p->data, .length = p->length};
        size_t size = packed_span11(r, i, 1);
        assert(unpack_blocks11(&read, data, size, block) && !read.left && !read.length);
        free(read.scratch);
        for (size_t j = 0; j < size; ++j)
            assert(data[j] == 1 + i);
    }
    assert((uint32_t)__builtin_popcountll(seen) == layers * (levels - 1));
    assert(free_packed11(m, cold.packed11) == cold.bytes);
    OK(grow_spill11(g, &s));
    assert(s.buffer.size == (8u << 20));
    OK(save_image11(g, &s, r, &cold));
    assert(s.reads == 4 && s.bytes == 2 * total);
    close_spill11(g, &s);
    evict_image11(g, r, cold);
    OK(restore_texture11(g, 0));
    for (uint32_t layer = 0; layer < layers; ++layer)
        assert(uploaded_mask(r, layer) == (((1u << levels) - 1) ^ (1u << (layer * 3 % levels))));
    printf("residency batch cube=%d subresources=%u reads=2 bytes=%zu OK\n", cube, layers * (levels - 1), total);
    free(data);
    black_gpu_destroy(g);
    assert(!bytes);
}

static void residency_noise(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    m->limit = 64u << 20;
    enum { width = 1024, size = width * width * 4 };
    uint32_t *src = malloc(size);
    assert(src);
    for (uint32_t i = 0; i < size / 4; ++i)
        src[i] = noise_word11(i);
    OK(black_gpu_texture(g, 0, width, width, 28, 1, 1, 0, 0));
    Pixels data = {.data = (const uint8_t *)src, .size = size, .pitch = width * 4};
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &data));
    age_images(g);
    Resource *r = &m->objects[0];
    VkImage image = r->image;
    size_t before = bytes;
    OK(relieve_images11(g, 1, UINT32_MAX));
    assert(!m->evictions11 && !idle_image11(g, 0) && r->image == image && bytes == before);
    // Recheck content only after a write, while protecting the next copy's source.
    memset(src, 0x45, size);
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &data));
    age_images(g);
    assert(idle_image11(g, 0));
    OK(black_gpu_mip_view(g, 1, 0, 0, 1, 0, 1, VIEW_2D, 28));
    m->pins11 = (uint32_t[]){1};
    m->pin_count11 = 1;
    OK(relieve_images11(g, 1, UINT32_MAX));
    assert(!m->evictions11 && r->image == image);
    m->pins11 = NULL;
    m->pin_count11 = 0;
    OK(relieve_images11(g, 1, UINT32_MAX));
    assert(m->evictions11 == 1 && r->packed11);
    OK(black_gpu_material_release(g, 0));
    OK(black_gpu_texture(g, 0, width, width, 28, 1, 1, 0, 0));
    assert(restore_texture11(g, 1) == VK_ERROR_INITIALIZATION_FAILED);
    free(src);
    black_gpu_destroy(g);
    assert(!bytes);
    puts("noise residency: skip unchanged data, pinned view and stale alias OK");
}

static void volume_bands(uint32_t room, int padded) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { w = 253, h = 158, d = 13, row = w * 4, size = row * h * d };
    uint32_t pitch = row + 16, slice = pitch * h + (padded ? 32 : 0);
    uint8_t *src = malloc(slice * d), *dst = malloc(size);
    assert(src && dst);
    for (unsigned z = 0; z < d; ++z)
        for (unsigned y = 0; y < h; ++y)
            memset(src + z * slice + y * pitch, z * 17 + y, pitch);
    m->limit = 2 * size + room;
    OK(black_gpu_volume11(g, 0, w, h, d, 28, 1, 0));
    OK(black_gpu_stage_buffer(g, 1, size));
    Pixels px = {src, slice * (d - 1) + pitch * (h - 1) + row, pitch, padded ? slice : 0};
    StageCopy read = {.src = 0, .width = w, .height = h, .pitch = row};
    assert(black_gpu_pixels(g, 0, 0, 1, (uint32_t[]){0, 0, w, h}, &px) == VK_ERROR_INITIALIZATION_FAILED);
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &px));
    for (int packed = 0; packed < 3; ++packed) {
        if (packed == 1) {
            age_images(g);
            OK(relieve_images11(g, 1, UINT32_MAX));
            assert(m->objects[0].packed11);
        } else if (packed == 2) {
            assert(m->objects[0].packed11 && m->packed_reads11 == size);
            OK(restore_texture11(g, 0));
            assert(m->restores11 == 1);
        }
        OK(black_gpu_stage_copy(g, 1, &read, NULL));
        int pending;
        OK(black_gpu_stage_read(g, 1, dst, size, 1, &pending));
        assert(!pending && m->limit == 2 * size + room && m->bytes <= m->limit);
        for (unsigned z = 0; z < d; ++z)
            for (unsigned y = 0; y < h; ++y)
                assert(!memcmp(src + z * slice + y * pitch, dst + (z * h + y) * row, row));
    }
    printf("volume bands room=%u padded=%d bytes=%d restored OK\n", room, padded, size);
    free(src);
    free(dst);
    black_gpu_destroy(g);
    assert(!bytes);
}

// An image can travel through staging and back without a wait or an upload.
// Exercise the ordinary buffer as well as the placed slice in buffer_pool12.
static void transfer_chain(uint32_t format) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    TexelBlock block = black_gpu_load_layout11(g, format);
    enum { width = 131, height = 135 };
    uint32_t row = blocks(width, block.dim) * block.bytes;
    uint32_t size = row * blocks(height, block.dim);
    assert(size);
    uint8_t *data = malloc(size), *out = malloc(size);
    assert(data && out);
    for (unsigned i = 0; i < size; ++i)
        data[i] = (uint8_t)((i * 1337) ^ (i >> 5));
    for (unsigned i = 0; i < 2; ++i)
        OK(black_gpu_texture(g, i, width, height, format, 1, 1, 0, 0));
    OK(black_gpu_stage_buffer(g, 2, size));
    StageCopy up = {.src = 2, .width = width, .height = height, .pitch = row};
    StageCopy read = {.src = 0, .width = width, .height = height, .pitch = row};
    assert(black_gpu_stage_upload11(g, 1, &up) == VK_ERROR_INITIALIZATION_FAILED);
    Pixels px = {data, size, row, 0};
    OK(black_gpu_pixels(g, 0, 0, 1, NULL, &px));
    OK(black_gpu_stage_copy(g, 2, &read, NULL));
    uint64_t batch = g->batch, uploads = g->stats.frame.upload_bytes;
    up.offset = block.bytes;
    assert(black_gpu_stage_upload11(g, 1, &up) == VK_ERROR_INITIALIZATION_FAILED);
    up.offset = 0;
    for (unsigned i = 0; i < 16; ++i) {
        OK(black_gpu_stage_upload11(g, 1, &up));
        read.src = 1;
        OK(black_gpu_stage_copy(g, 2, &read, NULL));
    }
    assert(g->batch == batch && g->recording && m->stage_bytes11 == 16 * size);
    assert(g->stats.frame.upload_bytes == uploads);
    int pending;
    OK(black_gpu_stage_read(g, 2, out, size, 1, &pending));
    assert(!pending && !memcmp(data, out, size));
    printf("direct stage format=%u transferred=%" PRIu64 " extra upload=0 waits=0 OK\n",
           format, m->stage_bytes11);
    free(data);
    free(out);
    black_gpu_destroy(g);
    assert(!bytes);
}

// The Vulkan buffer contains the entire chain, including alignment gaps.
// Older levels can have a different layout from untouched levels.
static void transfer_levels(uint32_t format) {
    Gpu *g = open_gpu();
    enum { width = 131, height = 135, levels = 8 };
    TexelBlock block = black_gpu_load_layout11(g, format);
    StageCopy copy[levels];
    uint32_t size = 16, payload = 0;
    for (unsigned i = 0; i < levels; ++i) {
        uint32_t w = mip_size(width, i), h = mip_size(height, i);
        uint32_t row = blocks(w, block.dim) * block.bytes;
        uint32_t pitch = row + block.bytes;
        copy[i] = (StageCopy){.src = 1, .level = i, .width = w, .height = h, .offset = size, .pitch = pitch};
        payload += row * blocks(h, block.dim);
        size += (pitch * blocks(h, block.dim) + 15) & ~15u;
    }
    OK(black_gpu_texture(g, 0, width, height, format, levels, 1, 0, 0));
    OK(black_gpu_stage_buffer(g, 1, size));
    OK(black_gpu_stage_buffer(g, 2, size));
    Resource *stage = &g->material->objects[1];
    uint8_t *expected = malloc(size), *result = malloc(size);
    assert(expected && result);
    for (unsigned i = 0; i < size; ++i)
        expected[i] = (uint8_t)((i * 7211) ^ (i >> 7));
    memcpy(stage->uniform.mapped, expected, size);
    uint8_t *second = g->material->objects[2].uniform.mapped;
    memcpy(second, expected, size);
    for (unsigned i = 0; i < levels; ++i)
        for (unsigned row = 0; row < blocks(copy[i].height, block.dim); ++row)
            memset(second + copy[i].offset + row * copy[i].pitch, 0x5a, copy[i].pitch - block.bytes);
    stage->initialized = 1;
    OK(black_gpu_stage_upload11(g, 0, &copy[1]));
    uint64_t batch = g->batch, uploaded = g->stats.frame.upload_bytes;
    uint64_t before = g->material->stage_bytes11;
    StageCopy last = copy[levels - 1];
    copy[levels - 1].offset = size;
    assert(black_gpu_stage_uploads11(g, 0, copy, levels) == VK_ERROR_INITIALIZATION_FAILED);
    copy[levels - 1] = last;
    copy[levels - 1].level--;
    assert(black_gpu_stage_uploads11(g, 0, copy, levels) == VK_ERROR_INITIALIZATION_FAILED);
    copy[levels - 1] = last;
    assert(g->material->stage_bytes11 == before);
    for (unsigned pass = 0; pass < 2; ++pass) {
        OK(black_gpu_stage_uploads11(g, 0, copy, levels));
        for (unsigned i = 0; i < levels; ++i) {
            StageCopy read = copy[i];
            read.src = 0;
            OK(black_gpu_stage_copy(g, 2, &read, NULL));
            copy[i].src = 2;
        }
    }
    assert(g->batch == batch && g->recording && g->stats.frame.upload_bytes == uploaded);
    assert(g->material->stage_bytes11 == before + 2 * payload);
    int pending;
    OK(black_gpu_stage_read(g, 2, result, size, 1, &pending));
    assert(!pending && !memcmp(result, expected, size));
    free(expected);
    free(result);
    black_gpu_destroy(g);
    assert(!bytes);
    printf("staging levels format=%u mixed layouts, pitches, validation and reuse OK\n", format);
}

#ifdef VK_EXT_host_image_copy
static PFN_vkCopyImageToMemoryEXT actual_read11;
static unsigned host_calls11;
static VkResult host_fault11;

static VkResult VKAPI_CALL read_fault11(VkDevice device, const VkCopyImageToMemoryInfoEXT *info) {
    assert(info->srcImage && info->regionCount && info->pRegions[0].pHostPointer);
    assert(info->srcImageLayout == VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
    if (!host_calls11++)
        return actual_read11(device, info);
    memset(info->pRegions[0].pHostPointer, 0xba, 8);
    return host_fault11;
}

static void host_save11(Gpu *g, size_t size, int fail) {
    Resource *r = &g->material->objects[0];
    if (!r->host_transfer11 || !g->host_read11) {
        puts("host snapshot: shader-read layout unavailable, testing transfer fallback");
        return;
    }
    age_images(g);
    Resource cold;
    Spill11 s = {0};
    actual_read11 = g->host_read11;
    g->host_read11 = read_fault11;
    host_calls11 = 0;
    host_fault11 = VK_ERROR_DEVICE_LOST;
    OK(open_spill11(g, &s, r));
    assert(save_image11(g, &s, r, &cold) == VK_ERROR_DEVICE_LOST);
    assert(!s.buffer.buffer && s.host_reads == 1 && s.reads == 1 && host_calls11 == 2);
    free_packed11(g->material, cold.packed11);
    close_spill11(g, &s);
    assert(r->image && !r->packed11);
    s = (Spill11){0};
    host_calls11 = 0;
    host_fault11 = VK_ERROR_OUT_OF_DEVICE_MEMORY;
    if (!fail)
        g->host_read11 = actual_read11;
    OK(open_spill11(g, &s, r));
    OK(save_image11(g, &s, r, &cold));
    assert(s.bytes == size && s.host_ready && s.host_failed == fail);
    if (fail)
        assert(s.reads > 1 && s.buffer.buffer && host_calls11 == 2 && s.host_reads == 1);
    else
        assert(s.reads == 1 && !s.buffer.buffer && s.host_reads > 6 && s.host_bytes == size);
    g->host_read11 = actual_read11;
    close_spill11(g, &s);
    evict_image11(g, r, cold);
    g->material->limit += 32u << 20;
    OK(restore_texture11(g, 0));
    printf("host snapshot: fail=%d waits=%" PRIu64 " host=%" PRIu64 " bytes=%zu\n",
           fail, s.reads, s.host_bytes, size);
}

static PFN_vkCopyMemoryToImageEXT copy_first11;
static unsigned copied_first11;
static VkResult VKAPI_CALL host_denied11(VkDevice device, const VkCopyMemoryToImageInfoEXT *copy) {
    assert(copy->dstImage && copy->regionCount && copy->pRegions[0].pHostPointer);
    if (copy_first11 && !copied_first11++)
        return copy_first11(device, copy);
    return VK_ERROR_OUT_OF_DEVICE_MEMORY;
}

static VkResult VKAPI_CALL host_lost11(VkDevice device, const VkCopyMemoryToImageInfoEXT *copy) {
    (void)device;
    assert(copy->regionCount && copy->pRegions[0].pHostPointer);
    return VK_ERROR_DEVICE_LOST;
}

static void host_restore_fault11(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { side = 2048, size = side * side / 2 };
    m->limit = 800u << 20;
    size_t prior = m->bytes = 768u << 20;
    OK(black_gpu_texture(g, 0, side, side, 71, 1, 1, 0, 0));
    if (m->objects[0].host_next11) {
        uint8_t *data = calloc(1, size);
        assert(data);
        Pixels src = {.data = data, .size = size, .pitch = side * 2};
        OK(black_gpu_pixels(g, 0, 0, 1, NULL, &src));
        free(data);
        PackedLayer11 *packet = m->objects[0].packed11;
        assert(packet);
        m->limit = m->bytes + size;
        g->host_copy11 = host_lost11;
        assert(restore_texture11(g, 0) == VK_ERROR_DEVICE_LOST);
        assert(!m->uploads && !m->host_fallback11 && !m->host_bytes11 && !m->host_restored11);
        assert(m->objects[0].packed11 == packet && !m->objects[0].image && packet->refs == 1);
    }
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}
#endif

// One BC1 cube of this shape is 6 x 11,184,824 bytes. Include row padding
// and sub-block edge mips. Mutate the source immediately after every face.
static void host_cube11(int fail, int packed) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { side = 4096, levels = 13, face = 11184824, count = 6, block = 8 };
    OK(black_gpu_texture(g, 0, side, side, 71, levels, count, 1, 0));
    assert(!m->bytes && m->objects[0].pending_image11 == face * count && !m->objects[0].memory);
    int supported = m->objects[0].host_next11 != 0;
    if (!supported || fail) {
        // Leave enough room for one large level on the fallback path.
        m->limit = face * count + (8u << 20);
    } else {
        m->limit = face * count;
    }
#ifdef VK_EXT_host_image_copy
    if (fail) {
        copy_first11 = packed ? g->host_copy11 : NULL;
        copied_first11 = 0;
        g->host_copy11 = host_denied11;
    }
#endif
    uint32_t padding = packed ? 0 : 2;
    Pixels src[levels];
    size_t length = 0;
    for (uint32_t i = 0; i < levels; ++i) {
        uint32_t blocks = ((side >> i) + 3) / 4;
        uint32_t pitch = (blocks + padding) * block;
        size_t span = (size_t)pitch * blocks;
        src[i] = (Pixels){.size = span - padding * block, .pitch = pitch};
        length += span;
    }
    uint8_t *input = malloc(length), *out = malloc(face);
    assert(input && out);
    OK(begin(g));
    uint64_t first = g->batch;
    for (uint32_t layer = 0; layer < count; ++layer) {
        for (size_t j = 0; j < length; ++j)
            input[j] = (uint8_t)((j * 31u + (j >> 11)) ^ (layer * 37u));
        uint8_t *p = input;
        for (uint32_t i = 0; i < levels; ++i) {
            src[i].data = p;
            p += src[i].size + padding * block;
        }
        if (!layer) {
            --src[levels - 1].size;
            assert(black_gpu_pixels(g, 0, 0, levels, NULL, src) == VK_ERROR_INITIALIZATION_FAILED);
            assert(!m->host_bytes11 && !m->objects[0].initialized);
            ++src[levels - 1].size;
        }
        OK(black_gpu_pixels(g, 0, layer * levels, levels, NULL, src));
        memset(input, 0xcc, length);
    }
    if (packed) {
        assert(m->objects[0].packed11 && !m->objects[0].image && !m->uploads);
        m->limit += m->bytes;
        OK(restore_texture11(g, 0));
#ifdef VK_EXT_host_image_copy
        if (supported && fail)
            assert(copied_first11 == 2);
#endif
    }
    uint64_t extra = g->batch - first;
    assert(m->objects[0].initialized == (1u << levels) - 1);
    assert(m->host_fallback11 == (supported && fail));
    assert(m->host_restored11 == (packed && supported && !fail ? face * count : 0));
    if (supported && !fail) {
        assert(!m->uploads && !extra && m->host_bytes11 == face * count);
    } else {
        assert(m->uploads && extra && !m->host_bytes11);
    }
    size_t upload = m->bytes - face * count;
    uint64_t uploaded = m->host_bytes11;
#ifdef VK_EXT_host_image_copy
    if (packed)
        host_save11(g, face * count, fail);
#endif
    m->limit += face;
    OK(black_gpu_stage_buffer(g, 1, face));
    for (uint32_t layer = 0; layer < count; ++layer) {
        uint32_t start = 0;
        for (uint32_t i = 0; i < levels; ++i) {
            uint32_t width = side >> i, blocks = (width + 3) / 4;
            StageCopy copy = {.src = 0, .level = layer * levels + i, .width = width, .height = width,
                              .offset = start, .pitch = blocks * block};
            OK(black_gpu_stage_copy(g, 1, &copy, NULL));
            start += blocks * blocks * block;
        }
        int pending;
        OK(black_gpu_stage_read(g, 1, out, face, 1, &pending));
        assert(start == face && !pending);
        size_t j = 0, k = 0;
        for (uint32_t i = 0; i < levels; ++i) {
            uint32_t blocks = ((side >> i) + 3) / 4;
            for (uint32_t y = 0; y < blocks; ++y) {
                for (uint32_t x = 0; x < blocks * block; ++x, ++j)
                    assert(out[k++] == (uint8_t)((j * 31u + (j >> 11)) ^ (layer * 37u)));
                j += padding * block;
            }
        }
        assert(j == length && k == face);
    }
    printf("BC cube supported=%d fail=%d packed=%d host=%" PRIu64 " transfer=%zu extra_batches=%" PRIu64
           " bytes=%u verified\n", supported, fail, packed, uploaded, upload, extra, face * count);
    free(input);
    free(out);
    black_gpu_destroy(g);
    assert(!bytes);
}

// The first scene can reserve many full-sized targets before it decides
// which ones to bind. Sparse MRT sets must charge just the named images,
// even when the second allocation fails and the game retries the set.
static void first_scene11(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { width = 3040, height = 1904, size = width * height * 4, count = 20 };
    assert(!m->bytes);
    size_t initial = ceiling = bytes;
    unsigned before = attempts;
    m->limit = size;
    g->tiles.late_clears11 = 1;
    for (uint32_t i = 0; i < 2 * count; i += 2) {
        OK(black_gpu_attachment11(g, i, width, height, 28, 1, (i / 2) & 1));
        OK(black_gpu_attachment_srv11(g, i + 1, i, 28, 0, 1));
        OK(black_gpu_clear_target11(g, i, 28, 0, (float[]){i == 0, i != 0, 0, 1}));
        assert(m->objects[i].image && !m->objects[i].memory && !m->objects[i + 1].view);
    }
    assert(!m->bytes && bytes == initial && before == attempts && m->deferred_clears11 == count);
    ceiling = UINT64_MAX;
    uint32_t pairs[] = {0, 28, UINT32_MAX, 0, 2, 28}, mips[] = {0, 0, 0};
    assert(black_gpu_set_colors11(g, pairs, mips, 3) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    assert(!m->pin_count11 && !g->colors11.count && m->bytes == size);
    VkDeviceMemory first = m->objects[0].memory;
    assert(first && !m->objects[2].memory && m->replayed_clears11 == 1);
    m->limit = 2 * size;
    OK(black_gpu_set_colors11(g, pairs, mips, 3));
    assert(g->colors11.count == 3 && m->objects[0].memory == first && m->bytes == 2 * size);
    assert(m->objects[2].memory && m->objects[2].memory != first && m->replayed_clears11 == 2);
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    OK(restore_texture11(g, 1));
    OK(restore_texture11(g, 3));
    assert(m->objects[1].view && m->objects[3].view && m->objects[1].view != m->objects[3].view);
    for (uint32_t i = 4; i < 2 * count; i += 2) {
        OK(black_gpu_material_release(g, i + 1));
        OK(black_gpu_material_release(g, i));
    }
    assert(m->bytes == 2 * size && !m->pin_count11);
    printf("first scene: declared=%u before_use=0 bound=%zu sparse MRT retry OK\n", count * size, m->bytes);
    black_gpu_destroy(g);
    assert(!bytes);
}

// A target with views but no contents needs neither a copy nor a fence.
// Cover attachment-only, storage-only and mixed images with several mips.
static void unused_targets11(int target, int storage) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { side = 1024, base = side * side * 4, levels = 3, size = base + base / 4 + base / 16 };
    const size_t prior = m->bytes = 768u << 20;
    m->limit = prior + size;
    if (target)
        OK(black_gpu_attachment11(g, 0, side, side, 28, levels, storage));
    else
        OK(black_gpu_texture(g, 0, side, side, 28, levels, 1, 0, storage));
    OK(black_gpu_mip_view(g, 1, 0, 1, 1, 0, 1, VIEW_2D, 28));
    Resource *r = m->objects, *v = r + 1;
    assert(!r->memory && !v->view && m->bytes == prior && r->pending_image11 == size);
    OK(restore_texture11(g, 1));
    assert(r->memory && v->view && m->bytes == m->limit && !unused_image11(g, 0));
    uint64_t serial = v->serial;
    ++g->frames;
    assert(unused_image11(g, 0));
    uint32_t view = 1;
    m->pins11 = &view;
    m->pin_count11 = 1;
    OK(relieve_images11(g, base, UINT32_MAX));
    assert(!m->evictions11 && r->memory);
    m->pins11 = NULL;
    m->pin_count11 = 0;
    if (target) {
        OK(black_gpu_set_target11(g, 0, 28, 2));
        assert(!unused_image11(g, 0));
        OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    }
    uint64_t batch = g->batch;
    OK(black_gpu_stage_buffer(g, 2, base / 4));
    assert(m->parked_unused11 == 1 && g->batch == batch && m->evicted_bytes11 == size);
    assert(!r->memory && !v->view && r->pending_image11 == size && v->pending_image11 == size);
    assert(v->serial > r->serial && r->serial > serial && !r->initialized);
    if (target)
        for (unsigned i = 0; i < levels; ++i)
            assert(r->attachment[i].mip == i && r->attachment[i].image == r->image);
    m->limit += base;
    deny_view = 1;
    assert(black_gpu_fill_view11(g, 1) == VK_ERROR_OUT_OF_HOST_MEMORY);
    deny_view = 0;
    assert(r->memory && r->pending_image11 && m->bytes == prior + size + base / 4);
    assert(black_gpu_fill_view11(g, 1) == 1);
    assert(!r->pending_image11 && !v->pending_image11 && v->view && uploaded_mask(r, 0) == 2);
    if (storage)
        assert(storage_view(m, v, 1));
    if (target)
        OK(black_gpu_clear_target11(g, 0, 28, 2, (float[]){1, 1, 1, 1}));
    uint8_t *out = malloc(base / 4);
    assert(out);
    for (unsigned i = 1; i <= (target ? 2 : 1); ++i) {
        StageCopy copy = {.src = 0, .level = i, .width = side >> i, .height = side >> i,
                          .pitch = (side >> i) * 4};
        OK(black_gpu_stage_copy(g, 2, &copy, NULL));
        int pending;
        OK(black_gpu_stage_read(g, 2, out, base / 4, 1, &pending));
        assert(!pending);
        for (unsigned j = 0; j < (base >> (2 * i)); ++j)
            assert(out[j] == (i == 1 ? 0 : 255));
    }
    free(out);
    ++g->frames;
    assert(!unused_image11(g, 0));
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

// Leave two full-screen targets untouched after creating their views.
// One ages out and one donates the exact allocation to a new owner.
static void idle_targets11(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { w = 3040, h = 1904, size = w * h * 4 };
    size_t prior = m->bytes = 768u << 20;
    m->limit = prior + 4 * size;
    for (uint32_t i = 0; i < 4; i += 2) {
        OK(black_gpu_attachment11(g, i, w, h, 28, 1, 0));
        OK(black_gpu_mip_view(g, i + 1, i, 0, 1, 0, 1, VIEW_2D, 28));
    }
    Resource *r = m->objects;
    assert(!r[0].memory && !r[2].memory && m->bytes == prior);
    OK(restore_texture11(g, 1));
    OK(restore_texture11(g, 3));
    VkDeviceMemory first = r[0].memory;
    assert(first && r[2].memory && first != r[2].memory && r[1].view && r[3].view);
    uint64_t batch = g->batch;
    g->frames += IDLE_FRAMES11 - 1;
    age_unused11(g);
    assert(m->bytes == prior + 2 * size);
    OK(black_gpu_set_target11(g, 0, 28, 0));
    uint32_t alias = 3;
    m->pins11 = &alias;
    m->pin_count11 = 1;
    ++g->frames;
    age_unused11(g);
    assert(m->bytes == prior + 2 * size && !m->parked_unused11);
    m->pins11 = NULL;
    m->pin_count11 = 0;
    age_unused11(g);
    assert(m->parked_unused11 == 1 && m->bytes == prior + size && !r[2].memory && !r[3].view);
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    attempts = 0;
    OK(black_gpu_attachment11(g, 4, w, h, 28, 1, 0));
    assert(!r[4].memory && r[0].memory == first && m->bytes == prior + size);
    OK(restore_texture11(g, 4));
    assert(r[4].memory == first && !r[0].memory && !r[1].view && !attempts && m->bytes == prior + size);
    assert(m->reused_images11 == 1 && m->parked_unused11 == 2 && batch == g->batch);
    OK(restore_texture11(g, 1));
    OK(restore_texture11(g, 3));
    assert(r[1].view && r[3].view && r[0].memory != first && r[2].memory != first);
    assert(r[0].memory != r[2].memory && m->bytes == prior + 3 * size && !g->tiles.error);
    printf("idle targets: returned=%u reused=%u protected and restored both views OK\n", size, size);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

// Loading leaves a large transfer, a cached target and a vertex buffer.
// Keep small updates on the smaller page, preserve outstanding transfers
// across the entire idle interval, then reclaim only the old allocations.
static void idle_pools11(void) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { large = 8 << 20, side = 1024, texture = side * side * 4 };
    OK(black_gpu_attachment11(g, 0, side, side, 28, 1, 0));
    OK(restore_texture11(g, 0));
    OK(black_gpu_material_release(g, 0));
    uint32_t id;
    OK(black_gpu_buffer_create(g, 3, large, NULL, &id));
    OK(begin(g));
    Page *page = geometry_buffer(g, id)->page;
    vkCmdFillBuffer(g->cmd, page->storage.buffer, page->offset, large, 0x11223344);
    page->used = g->batch;
    black_gpu_buffer_release(g, id);
    Upload *small, *big, *again;
    OK(upload_space(g, 4096, 16, &small));
    small->cursor += 4096;
    OK(upload_space(g, large, 16, &big));
    vkCmdFillBuffer(g->cmd, big->staging.buffer, big->cursor, large, 0x55667788);
    big->cursor += large;
    assert(big != small && m->uploads == big && g->geometry->bytes == large);
    size_t baseline = m->bytes;
    OK(black_gpu_submit(g));
    g->frames += IDLE_FRAMES11 - 1;
    age_cache11(g);
    assert(m->cache[SAMPLED_TEXTURE].count == 1 && m->bytes == baseline);
    ++g->frames;
    age_geometry11(g);
    age_uploads11(g);
    assert(g->geometry->bytes == large && m->bytes == baseline && m->uploads == big);
    OK(black_gpu_complete(g, 1));
    OK(begin(g));
    OK(upload_space(g, 4096, 16, &again));
    assert(again == small && !again->cursor && again->frame == g->frames);
    again->cursor += 4096;
    age_uploads11(g);
    age_cache11(g);
    age_geometry11(g);
    assert(m->uploads == small && !small->next && m->bytes == baseline - large - texture);
    assert(!m->cache[SAMPLED_TEXTURE].count && !g->geometry->bytes);
    OK(upload_space(g, large, 16, &big));
    big->cursor += large;
    OK(black_gpu_submit(g));
    OK(black_gpu_complete(g, 1));
    g->frames += IDLE_FRAMES11 - 1;
    age_uploads11(g);
    assert(m->uploads == big);
    OK(begin(g));
    OK(upload_space(g, large / 2, 16, &again));
    assert(again == big);
    again->cursor += large / 2;
    OK(black_gpu_submit(g));
    OK(black_gpu_complete(g, 1));
    ++g->frames;
    age_uploads11(g);
    assert(m->uploads == big);
    printf("idle pools: released=%u small=%zu pending protected, recent reuse OK\n",
           2 * large + texture, (size_t)small->staging.size);
    black_gpu_destroy(g);
    assert(!bytes);
}

// A completed plain image may donate its allocation. Both its SRV and
// the new owner must still produce their own pixels across bind failures.
static void clear_alias11(int dedicated) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { side = 1024, size = side * side * 4 };
    size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (64u << 20);
    only_image = dedicated;
    OK(black_gpu_attachment11(g, 0, side, side, 28, 1, 0));
    OK(restore_texture11(g, 0));
    only_image = 0;
    OK(black_gpu_attachment_srv11(g, 1, 0, 28, 0, 1));
    OK(black_gpu_clear_target11(g, 0, 28, 0, (float[]){1, 0, 0, 1}));
    Resource *r = m->objects, *v = r + 1;
    VkDeviceMemory memory = r->memory;
    uint64_t serial = v->serial;
    assert(memory && v->view && r->attachment->plain11 && !idle_clear11(g, 0));
    age_images(g);
    assert(idle_clear11(g, 0));
    OK(black_gpu_attachment11(g, 2, side, side, 28, 1, 0));
    OK(restore_texture11(g, 2));
    assert(m->reused_images11 == !dedicated && m->parked_clears11 == !dedicated);
    if (dedicated) {
        assert(r->memory == memory && r[2].memory != memory && v->serial == serial);
    } else {
        assert(r[2].memory == memory && !r->memory && !v->view);
        assert(r->serial > serial && v->serial > r->serial);
        assert(r->pending_image11 == size && v->pending_image11 == size && r->range.mask == 1);
    }
    OK(black_gpu_clear_target11(g, 2, 28, 0, (float[]){0, 0, 1, 1}));
    OK(black_gpu_set_target11(g, 2, 28, 0));
    Binding binding = {.number = 0, .layers = 1};
    DescriptorLayout *set;
    OK(material_layout(g, &binding, 1, DRAW11, &set));
    m->active = set;
    uint32_t view = 1;
    if (!dedicated) {
        deny_bind = 1;
        assert(black_gpu_bind(g, &view, 1) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
        deny_bind = 0;
        assert(!r->memory && !m->pin_count11 && r->attachment->plain11 && v->pending_image11);
    }
    OK(black_gpu_bind(g, &view, 1));
    assert(r->memory != r[2].memory && !v->pending_image11 && texture_view_ready(m, v, 1));
    assert(m->replayed_clears11 == !dedicated && m->bytes == prior + 2 * size);
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    OK(black_gpu_stage_buffer(g, 3, size));
    uint32_t *out = malloc(size);
    assert(out);
    for (unsigned i = 0; i <= 2; i += 2) {
        StageCopy copy = {.src = i, .width = side, .height = side, .pitch = side * 4};
        OK(black_gpu_stage_copy(g, 3, &copy, NULL));
        int pending;
        OK(black_gpu_stage_read(g, 3, (uint8_t *)out, size, 1, &pending));
        assert(!pending);
        for (unsigned j = 0; j < side * side; ++j)
            assert(out[j] == (i ? 0xffff0000u : 0xff0000ffu));
    }
    free(out);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

// A screen-sized replacement with only a few rows of transfer space.
// A cold attachment can make room for a single upload. If it is still
// bound, the transfer has to work with that small budget, without loss.
static void pressure_bands11(int pinned, int fresh) {
    Gpu *g = open_gpu();
    struct Material *m = g->material;
    enum { width = 3040, height = 1904, pitch = width * 4, size = pitch * height, room = 156 * pitch };
    size_t prior = m->bytes = 768u << 20;
    m->limit = prior + (96u << 20);
    OK(black_gpu_attachment11(g, 0, 3072, 2048, 28, 1, 0));
    OK(restore_texture11(g, 0));
    const float red[] = {1, 0, 0, 1};
    OK(black_gpu_clear_target11(g, 0, 28, 0, red));
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    age_images(g);
    assert(idle_image11(g, 0));
    if (pinned)
        OK(black_gpu_set_target11(g, 0, 28, 0));
    OK(black_gpu_texture(g, 1, width, height, 28, 1, 1, 0, 0));
    OK(restore_texture11(g, 1));
    if (!fresh) {
        assert(black_gpu_fill_view11(g, 1) == 1);
        OK(black_gpu_submit(g));
        OK(black_gpu_complete(g, 1));
    }
    int host = m->objects[1].host_next11 != 0;
    assert(!host || fresh);
    uint8_t *src = malloc(size), *out = malloc(size);
    assert(src && out);
    for (uint32_t i = 0; i < size; ++i)
        src[i] = (uint8_t)((i * 127) ^ (i >> 7) ^ (i >> 17));
    Pixels p = {.data = src, .size = size, .pitch = pitch};
    size_t limit = m->limit = m->bytes + room;
    uint64_t batch = g->batch;
    OK(pixels11(g, 1, 0, 1, NULL, &p, NULL, NORMAL_UPLOAD11));
    assert(m->bytes <= limit && m->limit == limit);
    uint64_t waits = g->batch - batch - 1;
    printf("pressure bands pinned=%d fresh=%d host=%d bytes=%u room=%u extra_batches=%" PRIu64
           " evictions=%" PRIu64 "\n", pinned, fresh, host, size, room, waits, m->evictions11);
    fflush(stdout);
    assert(waits == (pinned && !host ? 12 : 0) && m->evictions11 == (!pinned && !host));
    assert(m->parked_clears11 == (!pinned && !host));
    assert(m->host_bytes11 == (host ? size : 0) && (!host || !m->uploads));
    m->limit = prior + (120u << 20);
    OK(black_gpu_set_target11(g, UINT32_MAX, 0, 0));
    OK(black_gpu_stage_buffer(g, 2, size));
    StageCopy read = {.src = 1, .width = width, .height = height, .pitch = pitch};
    OK(black_gpu_stage_copy(g, 2, &read, NULL));
    int pending;
    OK(black_gpu_stage_read(g, 2, out, size, 1, &pending));
    assert(!pending && !memcmp(src, out, size));
    read = (StageCopy){.src = 0, .width = 32, .height = 32, .pitch = 128};
    OK(black_gpu_stage_copy(g, 2, &read, NULL));
    OK(black_gpu_stage_read(g, 2, out, size, 1, &pending));
    for (unsigned i = 0; i < 32 * 32; ++i)
        assert(((uint32_t *)out)[i] == 0xff0000ffu);
    free(src);
    free(out);
    m->bytes -= prior;
    black_gpu_destroy(g);
    assert(!bytes);
}

int main(void) {
    pending_depth11(1, 1);
    pending_depth11(6, 1);
    pending_depth11(1, 4);
    first_scene11();
    host_cube11(0, 0);
    host_cube11(1, 0);
    host_cube11(0, 1);
    host_cube11(1, 1);
#ifdef VK_EXT_host_image_copy
    host_restore_fault11();
#endif
    unused_targets11(1, 0);
    unused_targets11(0, 1);
    unused_targets11(1, 1);
    idle_targets11();
    idle_pools11();
    clear_alias11(0);
    clear_alias11(1);
    pressure_bands11(0, 0);
    pressure_bands11(1, 0);
    pressure_bands11(0, 1);
    pressure_bands11(1, 1);
    cold_packets();
    cold_shared();
    cold_collisions();
    cold_copy(0);
    cold_copy(1);
    cold_read_hazard();
    for (unsigned mode = 0; mode < 4; ++mode)
        cold_overwrite(mode);
    transfer_levels(28);
    transfer_levels(77);
    transfer_chain(28);
    transfer_chain(77);
    volume_bands(96u << 10, 1);
    volume_bands(480u << 10, 0);
    cached_readback11();
    residency_levels(61, 0);
    residency_levels(54, 0);
    residency_levels(28, 31);
    shared_snapshots11();
    residency_batch11(0);
    residency_batch11(1);
    residency_noise();
    alias_images();
    residency_target(0);
    residency_target(1);
    if (black_adreno_profile()) {
        adreno_profile();
        cold_views();
        cold_mip_edit();
        cold_access();
        return 0;
    }
    growth_headroom();
    storage_readbacks11();
    mapped_gaps12();
    guest_headroom();
    guest_transfers(0);
    guest_transfers(1);
    guest_heaps12();
    for (int limited = 0; limited < 3; ++limited) {
        for (int streamed = 0; streamed < 2; ++streamed) {
            cold_upload(61, limited, streamed);
            cold_upload(54, limited, streamed);
            cold_upload(28, limited, streamed);
            cold_upload(72, limited, streamed);
            cold_upload(77, limited, streamed);
        }
    }
    cold_access();
    cold_mip_edit();
    cold_views();
    cold_layers(12, 1, 0);
    cold_layers(6, 1, 0);
    cold_layers(9, 0, 0);
    cold_layers(9, 0, 1);
    cold_attachment(0);
    cold_attachment(1);
    pending_storage();
    buffer_pool12();
    printf("sizeof(Resource)=%zu sizeof(Material)=%zu\n", sizeof(Resource), sizeof(struct Material));
    for (int i = 0; i < 3; i++)
        for (int j = 0; j < 2; j++)
            scenario(i, j);
    for (int general = 0; general < 2; ++general) {
        upload_pressure(0, general);
        upload_pressure(1, general);
        upload_pressure(2, general);
    }
    large_upload(28, 1200 * 1024);
    large_upload(77, 1200 * 1024);
    large_upload(28, 192 * 1024);
    large_upload(77, 192 * 1024);
    depth_charge();
    negatives();
    abandoned();
    three_heaps();
    return 0;
}
