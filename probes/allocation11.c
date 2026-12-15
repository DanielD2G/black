#include <stdio.h>
#include <vulkan/vulkan.h>
#include <assert.h>

static VkDeviceMemory handles[128];
static VkDeviceSize sizes[128], bytes, ceiling = UINT64_MAX;
static unsigned attempts, heaps, heap, binds;
static int deny_bind;
static uint32_t real_type;
static VkResult forced;
static void probe_props(VkPhysicalDevice p, VkPhysicalDeviceMemoryProperties *out) {
    vkGetPhysicalDeviceMemoryProperties(p, out);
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
static VkResult alloc(VkDevice d, const VkMemoryAllocateInfo *a, const VkAllocationCallbacks *cb,
                      VkDeviceMemory *out) {
    VkMemoryAllocateInfo info = *a;
    if (heaps) {
        assert((a->memoryTypeIndex + 1) % 3 == heap);
        info.memoryTypeIndex = real_type;
    }
    ++attempts;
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
#define vkGetImageMemoryRequirements image_req
#define vkBindImageMemory probe_bind_image
#define vkAllocateMemory alloc
#define vkFreeMemory drop
#define vkGetPhysicalDeviceMemoryProperties probe_props
#include "../native/vulkan.c"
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
             : kind == 1 ? black_gpu_attachment11(g, 1, 64, 64, 28)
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
static void growth(void) {
    const uint64_t gib = 1ull << 30;
    Adapter adapter = {0};
    adapter.info.shared = 11784867840ull + 4294963200ull + 14929920ull;
    struct Material m = {.bytes = 1069785168, .limit = gib, .request11 = 5592432};
    Gpu g = {.adapter = &adapter, .material = &m};
    assert(!black_gpu_grow_material11(&g, 12 * gib, 4 * gib));
    assert(reserve_bytes(&g, m.request11) == VK_ERROR_OUT_OF_DEVICE_MEMORY);
    m.budget_denied11 = 1;
    assert(!black_gpu_grow_material11(&g, 12 * gib, 0));
    assert(!black_gpu_grow_material11(&g, 12 * gib, gib));
    assert(!black_gpu_grow_material11(&g, 6 * gib, 3 * gib));
    assert(m.limit == gib && m.bytes == 1069785168);
    assert(black_gpu_grow_material11(&g, 12 * gib, 3 * gib));
    assert(m.limit == gib + (128u << 20) && m.bytes == 1069785168);
    assert(!black_gpu_grow_material11(&g, 12 * gib, 3 * gib));
    OK(reserve_bytes(&g, m.request11));
    assert(m.bytes == 1075377600);
    m.bytes = m.limit;
    m.request11 = (256u << 20) + 1;
    assert(!black_gpu_grow_material11(&g, 12 * gib, 3 * gib));
    m.request11 = 256u << 20;
    adapter.info.dedicated = 4 * gib;
    assert(!black_gpu_grow_material11(&g, 12 * gib, 3 * gib));
    adapter.info.dedicated = 16 * gib;
    assert(black_gpu_grow_material11(&g, 16 * gib, 3 * gib));
    m.bytes = m.limit = 2 * gib;
    assert(!black_gpu_grow_material11(&g, 16 * gib, 3 * gib));
}

int main(void) {
    growth();
    printf("sizeof(Resource)=%zu sizeof(Material)=%zu\n", sizeof(Resource), sizeof(struct Material));
    for (int i = 0; i < 3; i++)
        for (int j = 0; j < 2; j++)
            scenario(i, j);
    negatives();
    three_heaps();
    return 0;
}
