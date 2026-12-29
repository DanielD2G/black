// Placed images can overlap. Unrelated images in a shared block cannot.
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

static Surface12 *place(ImageHeap12 *heap, unsigned id, uint64_t offset, uint64_t size) {
    Surface12 *s = calloc(1, sizeof(*s));
    assert(s);
    s->target.image = (VkImage)(uintptr_t)id;
    s->block_offset = offset;
    join_heap12(heap, s, size);
    return s;
}

static void remove_image(Gpu *g, Surface12 *s) {
    leave_heap12(g, s);
    free(s);
}

static void aliases(Gpu *g) {
    ImageHeap12 heap = {.refs = 1, .size = 1 << 20};
    Surface12 *first = place(&heap, 1, 4095, 2);
    for (unsigned i = 0; i < 80; ++i)
        assert(!place(&heap, i + 2, 8192 + 4096 * i, 4096)->inactive);
    assert(heap.occupants && !count_image12(first, 0));
    // The first image predates the index and straddles two pages.
    Surface12 *next = place(&heap, 82, 4097, 16);
    assert(!next->inactive);
    Surface12 *over = place(&heap, 83, 4096, 1);
    assert(over->inactive && count_image12(first, 0));
    Surface12 *slice = place(&heap, 1, 4095, 2);
    assert(!slice->inactive);
    remove_image(g, slice);
    remove_image(g, first);
    assert(!place(&heap, 84, 4096, 1)->inactive);
    // Once saturated a page must still be checked after many removals.
    for (unsigned i = 0; i < 300; ++i)
        assert(place(&heap, i + 85, 4096, 1)->inactive);
    for (unsigned i = 0; i < 300; ++i)
        remove_image(g, heap.images);
    assert(place(&heap, 385, 4096, 1)->inactive);
    while (heap.images)
        remove_image(g, heap.images);
    assert(heap.refs == 1);
    free(heap.occupants);
}

int main(void) {
    Catalog *catalog;
    uint32_t count;
    Gpu *g;
    CHECK(black_catalog_open(&catalog, &count));
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    aliases(g);
    Surface12 *sample, *target, *extra;
    CHECK(create_image12(g, 3, 32, 32, 1, 1, 28, 0, 1, &sample));
    uint32_t limit = g->adapter->limits.maxMemoryAllocationCount;
    g->adapter->limits.maxMemoryAllocationCount = g->allocation_count;
    CHECK(create_image12(g, 3, 32, 32, 1, 1, 28, 1, 1, &extra));
    g->adapter->limits.maxMemoryAllocationCount = limit;
    assert(sample->block && sample->block == extra->block);
    assert(sample->block_offset + sample->allocation_size <= extra->block_offset);
    CHECK(create_image12(g, 3, 32, 32, 1, 1, 28, 1, 1, &target));
    assert(target->block && target->block->size < sample->block->size);
    black_surface_release12(g, sample);
    black_surface_release12(g, extra);
    black_surface_release12(g, target);
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return 0;
}
