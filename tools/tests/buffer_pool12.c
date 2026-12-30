// A small upload should not keep a large transfer pool alive.
#include "../../native/vulkan.c"
#include <assert.h>
static uint64_t room = 1ull << 30;
static unsigned reads;
void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = 1ull << 30;
    *available = room;
    ++reads;
}

static void pressure(void) {
    Gpu *g = calloc(1, sizeof(*g));
    assert(g);
    const uint64_t mb = 1u << 20;
    Pool12 pools[9] = {0};
    for (int i = 8; i >= 0; --i) {
        pools[i].size = 8 * mb;
        pools[i].next = g->parked12;
        g->parked12 = &pools[i];
        g->parked_bytes12 += pools[i].size;
    }
    assert(excess_parked12(g) == pools && !reads);
    assert(!excess_parked12(g) && reads == 1);
    room = 20 * mb;
    for (g->frames = 1; g->frames < 32; ++g->frames)
        assert(!excess_parked12(g) && reads == 1);
    assert(excess_parked12(g) == pools + 1 && reads == 2);
    assert(!excess_parked12(g) && g->parked_bytes12 == 56 * mb);
    ++g->frames;
    assert(excess_parked12(g) == pools + 2);
    room = 72 * mb;
    g->frames = 64;
    assert(excess_parked12(g) == pools + 3);
    room = 128 * mb;
    g->frames = 96;
    assert(!excess_parked12(g) && g->parked_bytes12 == 40 * mb);
    room = 0;
    g->frames = 128;
    assert(!excess_parked12(g));
    room = 32 * mb;
    g->frames = 160;
    for (int i = 4; i < 7; ++i, ++g->frames)
        assert(excess_parked12(g) == pools + i);
    assert(!excess_parked12(g) && g->parked_bytes12 == 16 * mb);
    assert(take_parked12(g, 8 * mb) == pools + 7);
    assert(take_parked12(g, 8 * mb) == pools + 8);
    // A block awaiting retirement is counted but cannot be taken.
    g->parked_bytes12 = 80 * mb;
    assert(!excess_parked12(g));
    room = 1ull << 30;
    free(g);
}

// Use ordinary coherent memory for the shared mapping on MoltenVK. The
// creation, binding, reuse and release of the pieces all use real Vulkan.
static int shared_uploads(Gpu *g) {
    const uint64_t base = 1ull << 32;
    const VkDeviceSize alignment = g->placed_align12;
    g->placed_align12 = 65536;
    const uint64_t bytes = black_upload_shared12(g, 4096);
    assert(bytes && !black_upload_shared12(g, 4095));
    VkBuffer buffer;
    CHECK(placed_buffer12(g, bytes, &buffer));
    VkMemoryRequirements req;
    vkGetBufferMemoryRequirements(g->device, buffer, &req);
    Pool12 *pool;
    Heap12 owner = {0};
    CHECK(new_pool12(g, &owner, req, 1, 0, bytes, &pool));
    vkDestroyBuffer(g->device, buffer, NULL);
    assert(pool->size == bytes);
    pool->placed = view_alignment12(&g->adapter->limits);
    pool->guest = base;
    pool->shared = 1;
    uint64_t a, b, c;
    Heap12 *first = black_upload_piece12(g, 4096, &a);
    Heap12 *next = black_upload_piece12(g, 8192, &b);
    Heap12 *full = black_upload_piece12(g, 65536, &c);
    assert(first && next && full && a == base && b == a + 4096);
    assert(c == base + 65536);
    memset(first->storage.mapped, 0xaa, 4096);
    memset(next->storage.mapped, 0xbb, 8192);
    black_heap_release12(g, full);
    black_heap_release12(g, next);
    next = black_upload_piece12(g, 8192, &b);
    assert(next && b == a + 4096);
    for (size_t i = 0; i < 8192; ++i)
        assert(((uint8_t *)next->storage.mapped)[i] == 0);
    for (size_t i = 0; i < 4096; ++i)
        assert(((uint8_t *)first->storage.mapped)[i] == 0xaa);
    black_heap_release12(g, first);
    black_heap_release12(g, next);
    assert(g->parked_bytes12 == bytes);
    first = black_upload_piece12(g, 4096, &a);
    assert(first && a == base);
    for (size_t i = 0; i < 4096; ++i)
        assert(((uint8_t *)first->storage.mapped)[i] == 0);
    black_heap_release12(g, first);
    assert(take_parked12(g, bytes) == pool);
    pool->placed = 0;
    free_pool12(g, pool);
    g->placed_align12 = alignment;
    return 0;
}

int main(void) {
    pressure();
    Catalog *catalog;
    uint32_t count;
    Gpu *g;
    CHECK(black_catalog_open(&catalog, &count));
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    const uint64_t mb = 1u << 20;
    const uint64_t before = g->pool_bytes12;
    Heap12 *small, *large, *other;
    CHECK(black_heap_create12(g, UPLOAD12, mb, 0, &small));
    memset(small->storage.mapped, 0x5a, mb);
    CHECK(black_heap_create12(g, UPLOAD12, 12 * mb, 0, &large));
    // A medium transfer can use a smaller pool when the gap fits.
    assert(large->pool == small->pool && large->offset >= mb);
    black_heap_release12(g, large);
    // Force a separate pool, then check that its remaining space is reused.
    CHECK(black_heap_create12(g, UPLOAD12, 16 * mb, 0, &large));
    CHECK(black_heap_create12(g, UPLOAD12, 9 * mb, 0, &other));
    assert(small->pool != large->pool && other->pool == large->pool);
    assert(small->pool->size == 16 * mb && large->pool->size == 64 * mb);
    black_heap_release12(g, other);
    black_heap_release12(g, large);
    assert(g->pool_bytes12 == before + 16 * mb);
    // A full allocation table still permits reusing a compatible range.
    uint32_t limit = g->adapter->limits.maxMemoryAllocationCount;
    g->adapter->limits.maxMemoryAllocationCount = g->allocation_count;
    CHECK(black_heap_create12(g, UPLOAD12, 9 * mb, 0, &other));
    g->adapter->limits.maxMemoryAllocationCount = limit;
    assert(small->pool == other->pool);
    memset(other->storage.mapped, 0xc3, 9 * mb);
    for (size_t i = 0; i < mb; ++i)
        assert(((uint8_t *)small->storage.mapped)[i] == 0x5a);
    black_heap_release12(g, other);
    black_heap_release12(g, small);
    assert(g->pool_bytes12 == before);
    CHECK(shared_uploads(g));
    assert(g->pool_bytes12 == before);
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return 0;
}
