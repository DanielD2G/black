// A descriptor may move between slots. Only its bytes, address, list and batch
// decide whether a previous upload is still usable.
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

static uint32_t read_view(Gpu *g, const void *p, uint32_t size, uint64_t stamp) {
    uint32_t id;
    assert(!raw12(g, 0, p, size, stamp, &id));
    const Resource *r = &g->material->objects[id];
    assert(r->source == 0 && r->raw.bytes == size);
    assert(!memcmp((uint8_t *)g->material->objects[0].uniform.mapped + r->raw.offset, p, size));
    return id;
}

static uint32_t read_constant(Gpu *g, uint32_t slot, const void *p, uint32_t size, uint64_t stamp) {
    uint32_t id, offset;
    assert(!uniform12(g, slot, p, size, stamp, &id, &offset));
    assert(!id && offset + size <= PAGE_BYTES12);
    assert(!memcmp((uint8_t *)g->material->objects[id].uniform.mapped + offset, p, size));
    return offset;
}

static void constant_views(Gpu *g) {
    static struct Uniforms12 u;
    static _Alignas(256) uint8_t data[512][256];
    g->material->uniforms12 = &u;
    u.pages[0] = 1;
    for (unsigned i = 0; i < 512; ++i)
        memcpy(data[i] + 16, &i, sizeof(i));
    for (unsigned pass = 0; pass < 2; ++pass) {
        // A new batch may reuse the same source addresses and list stamp.
        ++g->batch;
        memset(g->material->objects[0].uniform.mapped, 0xff, PAGE_BYTES12);
        read_constant(g, 0, data[0], 256, 1);
        assert(!u.wide);
        for (unsigned i = 1; i < 512; ++i)
            read_constant(g, 0, data[i], 256, 1);
        assert(u.wide);
        // Two smaller views of the same block must still compare their addresses.
        uint32_t a = read_constant(g, 0, data[510], 32, 1);
        assert(read_constant(g, 0, data[510] + 32, 32, 1) != a);
        uint32_t saved = read_constant(g, 1, data[511], 256, 1);
        // Evict the content hit so only the address table can reuse this slice.
        read_constant(g, 1, data[509], 256, 0);
        assert(read_constant(g, 2, data[511], 256, 1) == saved);
        assert(read_constant(g, 3, data[511], 128, 1) != saved);
        saved = read_constant(g, 2, data[511], 256, 1);
        data[511][42]++;
        assert(read_constant(g, 2, data[511], 256, 2) != saved);
        data[511][42]++;
        read_constant(g, 2, data[511], 256, 0);
        data[511][42]++;
        read_constant(g, 2, data[511], 256, 0);
    }
}

int main(void) {
    // A host page and room for the views, without a driver.
    static Adapter adapter;
    adapter.limits.maxStorageBufferRange = PAGE_BYTES12;
    adapter.limits.minStorageBufferOffsetAlignment = 16;
    static struct Raw12 raw;
    raw.pages[0] = 1;
    static Resource views[128];
    enum { size = LARGE_BYTES12 + 16 };
    static uint8_t page[8 * PAGE_BYTES12], storage[size + SOURCES12 * 16];
    views[0].uniform.mapped = page;
    views[0].uniform.size = sizeof(page);
    static struct Material material = {.raw12 = &raw, .objects = views, .count = 1, .capacity = 128};
    static Gpu g = {.adapter = &adapter, .material = &material, .batch = 1};

    // Find two addresses with the same source slot, then give them
    // different contents but the same first and last words.
    uint8_t *seen[SOURCES12] = {0};
    uint8_t *data = NULL, *other = NULL;
    for (unsigned i = 0; i <= SOURCES12; ++i) {
        other = storage + i * 16;
        size_t slot = source12(raw.sources, other, size) - raw.sources;
        if (seen[slot]) {
            data = seen[slot];
            break;
        }
        seen[slot] = other;
    }
    assert(data);
    data[8] = 1;
    uint32_t first = read_view(&g, data, size, 1);
    assert(read_view(&g, other, size, 1) != first);
    assert(read_view(&g, data, size, 1) == first);
    assert(raw.used == 2);

    read_view(&g, data, LARGE_BYTES12, 1);
    data[42] = 1;
    read_view(&g, data, size, 2);
    data[42] = 2;
    read_view(&g, data, size, 0);
    data[42] = 3;
    read_view(&g, data, size, 0);
    for (unsigned i = 0; i < 2 * LARGE_RAW12; ++i) {
        data[42] = i;
        read_view(&g, data, size, 3 + i);
    }
    // A split batch can overwrite all the old pages within the same list.
    ++g.batch;
    memset(page, 0xff, sizeof(page));
    read_view(&g, data, size, 2 + LARGE_RAW12 * 2);
    assert(raw.used == 1);
    adapter.limits.minUniformBufferOffsetAlignment = 256;
    constant_views(&g);
    return 0;
}
