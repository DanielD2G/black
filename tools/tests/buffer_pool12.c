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
    Heap12 *first = black_host_piece12(g, UPLOAD12, 4096, &a);
    Heap12 *next = black_host_piece12(g, UPLOAD12, 8192, &b);
    Heap12 *full = black_host_piece12(g, UPLOAD12, 65536, &c);
    assert(first && next && full && a == base && b == a + 4096);
    assert(c == base + 65536);
    memset(first->storage.mapped, 0xaa, 4096);
    memset(next->storage.mapped, 0xbb, 8192);
    black_heap_release12(g, full);
    black_heap_release12(g, next);
    next = black_host_piece12(g, UPLOAD12, 8192, &b);
    assert(next && b == a + 4096);
    for (size_t i = 0; i < 8192; ++i)
        assert(((uint8_t *)next->storage.mapped)[i] == 0);
    for (size_t i = 0; i < 4096; ++i)
        assert(((uint8_t *)first->storage.mapped)[i] == 0xaa);
    // Mixed pieces share one allocation, never a range. Exercise a real
    // transfer into a persistently mapped readback at a nonzero offset.
    black_heap_release12(g, next);
    next = black_host_piece12(g, READBACK12, 8192, &b);
    assert(next && b == a + 4096 && next->pool == first->pool);
    assert(black_upload_direct12(first, 0, 0) && !black_upload_direct12(next, 0, 1));
    assert(!black_host_piece12(g, DEFAULT12, 4096, &c));
    uint8_t *guest = (uint8_t *)pool->mapped + (b - base);
    assert(guest == next->storage.mapped);
    CHECK(black_heap_copy12(g, next, 128, first, 0, 4096, first->storage.mapped));
    CHECK(black_gpu_submit12(g, 0));
    assert(black_heap_read12(g, next, 128, guest + 128, 4096) == VK_ERROR_INITIALIZATION_FAILED);
    CHECK(black_gpu_complete(g, 1));
    // Visible before any CPU publication, with both guard regions intact.
    for (size_t i = 0; i < 8192; ++i)
        assert(guest[i] == (i >= 128 && i < 4224 ? 0xaa : 0));
    CHECK(black_heap_read12(g, next, 128, guest + 128, 4096));
    assert(black_heap_settled12(next, 4097, guest, 4096) == VK_ERROR_INITIALIZATION_FAILED);
    assert(black_heap_settled12(first, 0, guest, 1) == VK_ERROR_INITIALIZATION_FAILED);
    uint8_t separate[4096];
    CHECK(black_heap_settled12(next, 128, separate, sizeof(separate)));
    assert(!memcmp(separate, first->storage.mapped, sizeof(separate)));
    black_heap_release12(g, first);
    black_heap_release12(g, next);
    assert(g->parked_bytes12 == bytes);
    first = black_host_piece12(g, UPLOAD12, 4096, &a);
    assert(first && a == base);
    for (size_t i = 0; i < 4096; ++i)
        assert(((uint8_t *)first->storage.mapped)[i] == 0);
    black_heap_release12(g, first);
    Heap12 *whole = black_host_reuse12(g, READBACK12, bytes, &a);
    assert(whole && a == base && whole->kind == READBACK12 && whole->storage.mapped == pool->mapped);
    assert(black_upload_park12(g, whole, a));
    black_heap_release12(g, whole);
    assert(take_parked12(g, bytes) == pool);
    pool->placed = 0;
    free_pool12(g, pool);
    g->placed_align12 = alignment;
    return 0;
}

// Exercise the same page selection as a placed driver with real coherent
// storage on Metal. Two submitted views must keep different index bytes.
static int mapped_geometry(Gpu *g) {
    const uint64_t base = 1ull << 32;
    const VkDeviceSize alignment = g->placed_align12;
    uint32_t id;
    CHECK(black_gpu_buffer_create(g, 3, 3 * DIRECT_UNIT11, NULL, &id));
    GeometryBuffer *b = geometry_buffer(g, id);
    uint64_t need = 0;
    g->placed_align12 = 0;
    assert(!black_gpu_map_geometry11(g, id, 1, &need) && !need);
    g->placed_align12 = 65536;
    assert(!black_gpu_map_geometry11(g, id, 0, &need) && !need);
    assert(!black_gpu_map_geometry11(g, id, 1, &need) && need == DIRECT_BLOCK11);
    Heap12 *up, *down;
    CHECK(black_heap_create12(g, UPLOAD12, need, 0, &up));
    CHECK(black_heap_create12(g, READBACK12, 65536, 0, &down));
    GeometryChunk *chunk = calloc(1, sizeof(*chunk) + 64 * sizeof(Page));
    assert(chunk);
    link_direct11(g, chunk, up, base);
    const Index index = {.id = id, .format = 57};
    uint64_t uploaded = g->stats.frame.upload_bytes;
    for (unsigned i = 0; i < 2; ++i) {
        uint64_t at = black_gpu_map_geometry11(g, id, 1, NULL);
        assert(at == base + i * b->size);
        uint16_t *values = (uint16_t *)((uint8_t *)up->storage.mapped + (at - base));
        assert(values == b->page->storage.mapped && !b->mirror);
        values[0] = i + 1;
        values[1] = i + 8;
        CHECK(black_gpu_buffer_written11(g, id, (uint8_t *)values, 1));
        uint32_t lo, hi;
        int known = 1, moved = 0;
        CHECK(index_bounds(g, &index, 0, 2, &lo, &hi, &known, &moved, NULL));
        assert(known && !moved && lo == i + 1 && hi == i + 8);
        assert(index_bounds(g, &index, b->size / 2, 1, &lo, &hi, &known, &moved, NULL) == INDEX_RANGE_ERROR);
        CHECK(begin(g));
        Bound bound = index_bound(g, &index);
        VkBufferCopy copy = {bound.offset, i * 4, 4};
        vkCmdCopyBuffer(g->cmd, bound.buffer, down->storage.buffer, 1, &copy);
        g->host_write12 = 1;
        assert(!black_gpu_map_geometry11(g, id, 0, NULL));
    }
    assert(uploaded == g->stats.frame.upload_bytes && held_pages(g, chunk) == 63);
    CHECK(black_gpu_submit12(g, 0));
    black_gpu_buffer_release(g, id);
    assert(!chunk->live && held_pages(g, chunk) == 63);
    assert(!trim_direct11(g));
    CHECK(black_gpu_complete(g, 1));
    const uint16_t expected[] = {1, 8, 2, 9};
    assert(!memcmp(expected, down->storage.mapped, sizeof(expected)));
    assert(!held_pages(g, chunk));
    CHECK(black_gpu_buffer_create(g, 1, DIRECT_BLOCK11, NULL, &id));
    assert(black_gpu_map_geometry11(g, id, 1, NULL) == base && chunk->live == UINT64_MAX);
    assert(black_gpu_map_geometry11(g, id, 0, NULL) == base);
    assert(!direct_page11(g, 1));
    black_gpu_buffer_release(g, id);
    assert(!held_pages(g, chunk));
    black_heap_release12(g, down);
    assert(trim_direct11(g) && !g->geometry->direct11 && !can_grow_direct11(g, DIRECT_BLOCK11));
    g->frames += 60;
    assert(can_grow_direct11(g, DIRECT_BLOCK11));
    g->placed_align12 = alignment;
    return 0;
}

// Share a coherent buffer with live vertices. Both transfers write at a
// nonzero offset, including a partial copy after the first map.
static int mapped_stage(Gpu *g) {
    const uint64_t base = 1ull << 32;
    const VkDeviceSize alignment = g->placed_align12;
    enum { SIDE = 64, SIZE = SIDE * SIDE * 4 };
    uint64_t guest, need;
    g->placed_align12 = 0;
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 0, &guest, &need));
    assert(!guest && !need);
    g->placed_align12 = 65536;
    CHECK(black_gpu_map_stage11(g, 0, DIRECT_BLOCK11 + 1, 0, &guest, &need));
    assert(!guest && need == DIRECT_BLOCK11 + 65536);
    CHECK(black_gpu_map_stage11(g, 0, DIRECT_MAX11 + 1, 0, &guest, &need));
    assert(!guest && !need);
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 0, &guest, &need));
    assert(!guest && need == DIRECT_BLOCK11);
    Heap12 *heap;
    CHECK(black_heap_create12(g, UPLOAD12, need, 0, &heap));
    GeometryChunk *chunk = calloc(1, sizeof(*chunk) + 64 * sizeof(Page));
    assert(chunk);
    link_direct11(g, chunk, heap, base);
    Page *guard = direct_page11(g, SIZE);
    assert(guard && guard->offset == 0);
    memset(guard->storage.mapped, 0x5a, SIZE);
    CHECK(black_gpu_stage_buffer(g, 0, SIZE));
    CHECK(black_gpu_material_release(g, 0));
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 0, &guest, &need));
    assert(guest == base + SIZE && !need && chunk->live == 3);
    uint8_t *mapped = (uint8_t *)heap->storage.mapped + SIZE;
    assert(mapped == g->material->objects[0].uniform.mapped);
    CHECK(black_gpu_texture(g, 1, SIDE, SIDE, 28, 1, 1, 0, 0));
    uint8_t bytes[SIZE];
    for (unsigned i = 0; i < SIZE; ++i)
        bytes[i] = (uint8_t)(i ^ (i >> 8));
    const Pixels src = {.data = bytes, .size = SIZE, .pitch = SIDE * 4};
    StageCopy region = {.src = 1, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    CHECK(black_gpu_pixels(g, 1, 0, 1, NULL, &src));
    CHECK(black_gpu_stage_copy(g, 0, &region, NULL));
    int pending = 0;
    CHECK(black_gpu_stage_read(g, 0, mapped, SIZE, 1, &pending));
    assert(!pending && !memcmp(mapped, bytes, SIZE));
    memset(mapped, 0xef, SIZE);
    region.width = 4;
    region.height = 2;
    region.offset = 16;
    CHECK(black_gpu_stage_copy(g, 0, &region, mapped));
    CHECK(black_gpu_stage_read(g, 0, mapped, SIZE, 1, &pending));
    for (unsigned i = 0; i < SIZE; ++i) {
        const unsigned col = i % region.pitch;
        int changed = i < 2 * region.pitch && col >= 16 && col < 32;
        assert(mapped[i] == (changed ? bytes[i - 16] : 0xef));
        assert(((uint8_t *)guard->storage.mapped)[i] == 0x5a);
    }
    // A nonzero page and row offset must both reach the copy command.
    // Read from this slice, then write it again in the same batch. The
    // source texture contains zeros outside its first partial write.
    CHECK(black_gpu_texture(g, 2, SIDE, SIDE, 28, 1, 1, 0, 0));
    StageCopy from = {.src = 0, .width = 4, .height = 2, .x = 7, .y = 3,
                      .offset = 16, .pitch = SIDE * 4};
    uint64_t uploaded = g->stats.frame.upload_bytes;
    CHECK(black_gpu_stage_upload11(g, 2, &from));
    assert(g->material->stage_bytes11 == 32 && g->stats.frame.upload_bytes == uploaded);
    StageCopy back = {.src = 2, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    CHECK(black_gpu_stage_copy(g, 0, &back, NULL));
    CHECK(black_gpu_stage_read(g, 0, mapped, SIZE, 1, &pending));
    for (unsigned i = 0; i < SIZE; ++i) {
        unsigned row = i / back.pitch, x = i % back.pitch;
        int written = row >= 3 && row < 5 && x >= 28 && x < 44;
        assert(mapped[i] == (written ? bytes[(row - 3) * back.pitch + x - 28] : 0));
        assert(((uint8_t *)guard->storage.mapped)[i] == 0x5a);
    }
    CHECK(black_gpu_stage_copy(g, 0, &region, NULL));
    CHECK(black_gpu_stage_upload11(g, 2, &from));
    CHECK(black_gpu_material_release(g, 2));
    CHECK(black_gpu_material_release(g, 0));
    assert(chunk->live == 1 && held_pages(g, chunk) == 3);
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 0, &guest, &need));
    assert(guest == base + 2 * SIZE);
    CHECK(black_gpu_submit(g));
    CHECK(black_gpu_complete(g, 1));
    CHECK(black_gpu_material_release(g, 0));
    // Reuse the dirty first slice for a CPU-written staging texture. It
    // starts zeroed and may go directly to an image on the first Unmap.
    size_t limit = g->material->limit;
    g->material->limit = g->material->bytes;
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 1, &guest, &need));
    assert(!guest && !need && chunk->live == 1);
    g->material->limit = limit;
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 1, &guest, &need));
    assert(guest == base + SIZE && !need);
    for (unsigned i = 0; i < SIZE; ++i) {
        assert(!mapped[i] && ((uint8_t *)guard->storage.mapped)[i] == 0x5a);
        mapped[i] = (uint8_t)~bytes[i];
    }
    StageCopy fill = {.src = 0, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    CHECK(black_gpu_stage_upload11(g, 1, &fill));
    assert(in_flight(g, g->material->objects[0].referenced));
    back.src = 1;
    CHECK(black_gpu_stage_copy(g, 0, &back, NULL));
    CHECK(black_gpu_stage_read(g, 0, mapped, SIZE, 1, &pending));
    assert(!pending && g->material->stage_bytes11 == 64 + SIZE);
    for (unsigned i = 0; i < SIZE; ++i)
        assert(mapped[i] == (uint8_t)~bytes[i]);
    CHECK(black_gpu_material_release(g, 0));
    CHECK(black_gpu_material_release(g, 1));
    release_geometry_page(g, guard);
    assert(!held_pages(g, chunk));
    assert(trim_direct11(g));
    g->placed_align12 = alignment;
    return 0;
}

// The backing is real coherent Vulkan memory. As for mapped_geometry,
// model only the guest reservation on drivers without placed mapping.
static int mapped_large(Gpu *g) {
    const uint64_t base = 1ull << 32;
    const VkDeviceSize alignment = g->placed_align12;
    const size_t initial = g->geometry->bytes;
    enum { SIDE = 1024, SIZE = SIDE * SIDE * 4 };
    g->frames += 60;
    g->placed_align12 = 65536;
    uint64_t guest, need;
    assert(!can_grow_direct11(g, SIZE + 1) && !can_grow_direct11(g, DIRECT_MAX11 + 65536));
    assert(can_grow_direct11(g, DIRECT_MAX11));
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 1, &guest, &need));
    assert(!guest && need == SIZE);
    Heap12 *heap;
    CHECK(black_heap_create12(g, UPLOAD12, need, 0, &heap));
    GeometryChunk *chunk = calloc(1, sizeof(*chunk) + sizeof(Page));
    assert(chunk);
    link_direct11(g, chunk, heap, base);
    assert(g->geometry->bytes == initial + SIZE && !direct_page11(g, DIRECT_UNIT11));
    assert(!can_grow_direct11(g, DIRECT_MAX11));
    assert(can_grow_direct11(g, DIRECT_MAX11 - SIZE) && can_grow_direct11(g, DIRECT_BLOCK11));
    assert(!direct_page11(g, SIZE + 1));
    uint32_t *mapped = heap->storage.mapped;
    memset(mapped, 0, SIZE);
    chunk->pristine11 = UINT64_MAX;
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 1, &guest, &need));
    assert(guest == base && !need && chunk->live == UINT64_MAX);
    CHECK(black_gpu_material_release(g, 0));
    assert(!chunk->pristine11 && !held_pages(g, chunk));
    memset(mapped, 0xaa, SIZE);
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 1, &guest, &need));
    assert(guest == base && !need && chunk->live == UINT64_MAX);
    for (unsigned i = 0; i < SIZE / 4; ++i) {
        assert(!mapped[i]);
        mapped[i] = 123u * i + 7;
    }
    CHECK(black_gpu_texture(g, 1, SIDE, SIDE, 28, 1, 1, 0, 0));
    StageCopy copy = {.src = 0, .width = SIDE, .height = SIDE, .pitch = SIDE * 4};
    uint64_t uploads = g->stats.frame.upload_bytes;
    CHECK(black_gpu_stage_upload11(g, 1, &copy));
    assert(g->stats.frame.upload_bytes == uploads);
    CHECK(black_gpu_material_release(g, 0));
    assert(!chunk->live && held_pages(g, chunk) == UINT64_MAX && !direct_page11(g, SIZE));
    CHECK(black_gpu_submit12(g, 0));
    g->frames += IDLE_FRAMES11;
    assert(!release_direct11(g, 1));
    assert(!trim_direct11(g) && !direct_page11(g, SIZE));
    CHECK(black_gpu_complete(g, 1));
    CHECK(black_gpu_map_stage11(g, 0, SIZE, 0, &guest, &need));
    assert(guest == base && !need);
    memset(mapped, 0, SIZE);
    copy.src = 1;
    CHECK(black_gpu_stage_copy(g, 0, &copy, NULL));
    int pending;
    CHECK(black_gpu_stage_read(g, 0, (uint8_t *)mapped, SIZE, 1, &pending));
    assert(!pending);
    for (unsigned i = 0; i < SIZE / 4; ++i)
        assert(mapped[i] == 123u * i + 7);
    CHECK(black_gpu_material_release(g, 0));
    CHECK(black_gpu_material_release(g, 1));
    uint32_t id;
    CHECK(black_gpu_buffer_create(g, 3, SIZE - 128, NULL, &id));
    assert(g->geometry->bytes == initial + SIZE * 2 - 128);
    assert(!black_gpu_map_geometry11(g, id, 0, &need) && !need);
    assert(black_gpu_map_geometry11(g, id, 1, &need) == base && !need);
    assert(g->geometry->bytes == initial + SIZE);
    assert(geometry_buffer(g, id)->page->storage.mapped == mapped);
    g->frames += IDLE_FRAMES11;
    assert(!release_direct11(g, 1));
    black_gpu_buffer_release(g, id);
    g->frames += IDLE_FRAMES11 - 1;
    assert(!release_direct11(g, 1));
    ++g->frames;
    assert(release_direct11(g, 1) && g->geometry->bytes == initial && !g->geometry->direct11);
    assert(can_grow_direct11(g, SIZE));
    g->placed_align12 = alignment;
    puts("large mapped staging: 4 MiB round trip, fences, geometry reuse and trim OK");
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
    CHECK(mapped_geometry(g));
    CHECK(mapped_stage(g));
    CHECK(mapped_large(g));
    assert(g->pool_bytes12 == before);
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return 0;
}
