// Read the version of each draw twice: on the CPU while recording, and by a
// Vulkan copy which can only run after all the writes in the batch.
#include "../../native/vulkan.c"
#include <assert.h>

void black_host_memory(uint64_t *total, uint64_t *available) {
    *total = *available = 1ull << 30;
}

static void bind_uniform(Gpu *g, uint32_t vectors) {
    const Binding binding = {.number = 144, .vectors = vectors};
    const uint32_t id = 0;
    struct Material *m = g->material;
    m->bound = NULL;
    assert(!material_layout(g, &binding, 1, DRAW11, &m->active));
    assert(!black_gpu_bind(g, &id, 1));
}

static void readers(Gpu *g, const uint32_t *words) {
    const Resource *r = g->material->objects;
    assert(r->shadowed);
    for (unsigned i = 0; i < 4; ++i)
        assert(constant11(r, i) == words[i]);
    assert(!constant11(r, 4) && !constant11(r, UINT16_MAX));

    Place11 *p = calloc(1, sizeof(*p) + sizeof(*p->at));
    Faded11 *f = calloc(1, sizeof(*f) + sizeof(*f->at));
    assert(p && f);
    Variant v = {.place11 = p, .faded11 = f, .descriptors = g->material->active};
    DrawOp11 d = {.variant = &v, .count = 3, .instances = 1};
    uint64_t prefix = sign11(g, &d, NULL, NULL);
    p->count = 1;
    p->at[0].kind = PLACE_WHOLE11;
    assert(sign11(g, &d, NULL, NULL) == sign_words11(prefix, words, 16));
    p->at[0].kind = PLACE_VALUE11;
    p->at[0].word = 2;
    assert(sign11(g, &d, NULL, NULL) == sign_mix11(prefix, words[2]));
    p->at[0].kind = PLACE_ZERO11;
    assert(!!chosen11(g->material, p) == !words[2]);
    p->at[0].kind = PLACE_OTHER11;
    assert(!!chosen11(g->material, p) == !!words[2]);

    f->count = f->outputs = 1;
    f->needs[0] = f->at[0].components = 1;
    f->at[0].word = 2;
    g->draw->active = &v;
    assert(faded11(g) == !words[2]);
    g->draw->active = NULL;
    free(f);
    free(p);
}

static int versions(int dynamic) {
    Catalog *catalog;
    uint32_t count;
    Gpu *g;
    CHECK(black_catalog_open(&catalog, &count));
    CHECK(black_gpu_create(&g, catalog, 0, 0));
    CHECK(black_gpu_target(g, 8, 8));
    if (!dynamic)
        g->adapter->limits.maxDescriptorSetUniformBuffersDynamic = 0;
    g->draw = calloc(1, sizeof(*g->draw));
    assert(g->draw);
    g->prime11.active = 1; // Exercise signatures even on hosts without dynamic depth.
    CHECK(black_gpu_uniform(g, 0, 16));
    Resource *r = g->material->objects;
    bind_uniform(g, 1);
    assert(g->material->active->dynamic_count == (unsigned)dynamic);
    assert(r->initialized && !r->shadowed);

    uint32_t expected[10][8] = {0};
    CHECK(black_gpu_staging_bytes(g, sizeof(expected)));
    int wrapped = 0;
    for (unsigned batch = 0; batch < 3; ++batch) {
        unsigned writes = batch == 1 ? 8 : 10;
        CHECK(begin(g));
        for (unsigned i = 0; i < writes; ++i) {
            unsigned n = batch * 10 + i + 1;
            uint32_t data[4] = {n, ~n, n & 1 ? 0 : 0x3f800000, n * 127};
            if (!batch && i == 1) {
                // A failed rotation must leave all readers on the previous version.
                uint32_t limit = g->adapter->limits.maxMemoryAllocationCount;
                g->adapter->limits.maxMemoryAllocationCount = g->allocation_count;
                assert(black_gpu_constants(g, 0, data, 16) == VK_ERROR_TOO_MANY_OBJECTS);
                g->adapter->limits.maxMemoryAllocationCount = limit;
                readers(g, expected[0]);
            }
            memcpy(expected[i], data, sizeof(data));
            uint32_t offset = r->uniform_offset;
            VkBuffer buffer = r->uniform.buffer;
            CHECK(black_gpu_constants(g, 0, data, sizeof(data)));
            memset(data, 0, sizeof(data));
            wrapped |= buffer == r->uniform.buffer && offset && !r->uniform_offset;
            if (!batch && i == 4) {
                assert(r->uniform_offset);
                bind_uniform(g, 2); // Widen while earlier slices are still in flight.
                assert(!r->uniform_offset && r->uniform.size == 32);
            }
            CHECK(settle_material(g));
            readers(g, expected[i]);
            if (dynamic)
                assert(g->material->offsets12[0] == r->uniform_offset);
            else
                assert(g->material->bound->serial >= r->offset_serial);
            VkBufferCopy copy = {dynamic ? g->material->offsets12[0] : r->uniform_offset,
                                 i * sizeof(expected[i]), r->uniform.size};
            vkCmdCopyBuffer(g->cmd, r->uniform.buffer, g->readback.buffer, 1, &copy);
        }
        g->host_write12 = 1;
        CHECK(black_gpu_submit(g));
        CHECK(black_gpu_complete(g, 1));
        for (unsigned i = 0; i < writes; ++i)
            assert(!memcmp((uint8_t *)g->readback.mapped + i * sizeof(expected[i]), expected[i],
                           !batch && i < 4 ? 16 : 32));
    }
    assert(wrapped);
    g->prime11.active = 0;
    CHECK(black_gpu_constants(g, 0, expected[0], 16));
    assert(!r->shadowed);
    g->prime11.active = 1;
    CHECK(black_gpu_constants(g, 0, expected[1], 16));
    readers(g, expected[1]);
    VkBuffer recycled = r->uniform.buffer;
    CHECK(black_gpu_material_release(g, 0));
    CHECK(black_gpu_uniform(g, 0, 16));
    assert(r->uniform.buffer == recycled && !r->shadowed && !r->initialized && !r->uniform_offset);
    CHECK(black_gpu_structured11(g, 1, 16, 4, 8));
    CHECK(black_gpu_constants(g, 1, expected[0], 16));
    assert(!g->material->objects[1].shadowed);
    black_gpu_destroy(g);
    black_catalog_release(catalog);
    return 0;
}

int main(void) {
    CHECK(versions(1));
    CHECK(versions(0));
    return 0;
}
