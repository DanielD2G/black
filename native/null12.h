#pragma once

// Explicit null descriptors on devices without robustness2. Images and heaps
// live on the normal device lists. Only their small lookup table is separate.
typedef struct ZeroView12 {
    struct ZeroView12 *next;
    Surface12 *surface;
    uint32_t dim, format, storage;
} ZeroView12;

static void free_zero_views12(Gpu *g) {
    while (g->zero_views12) {
        ZeroView12 *v = g->zero_views12;
        g->zero_views12 = v->next;
        free(v);
    }
}

int black_zero_view12(Gpu *g, uint32_t dim, uint32_t format, uint32_t storage, Bound12 *out) {
    if (!g || !dim || dim > 10 || (dim != 1 && !dxgi_format12(format)))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    if (g->ahead12)
        return VK_NOT_READY;
    if (dim == 1) {
        Heap12 **slot = storage ? &g->sink12 : &g->zero_tile12;
        if (!*slot)
            CHECK(black_heap_create12(g, DEFAULT12, 65536, 1, slot));
        if (storage && !(*slot)->initialize) {
            CHECK(begin(g));
            access12(g, *slot, VK_ACCESS_TRANSFER_WRITE_BIT);
            vkCmdFillBuffer(g->cmd, (*slot)->storage.buffer, 0, VK_WHOLE_SIZE, 0);
        }
        *out = (Bound12){.heap = *slot, .bytes = 65536, .sampler = {0, 0, format, 1}};
        return VK_SUCCESS;
    }
    const uint32_t slices = dim >= 9 ? 6 : dim == 3 ? 2 : 1;
    const uint32_t samples = dim == 6 || dim == 7 ? 4 : 1;
    ZeroView12 *v = g->zero_views12;
    while (v && (v->dim != dim || v->format != format || v->storage != storage))
        v = v->next;
    if (!v) {
        Surface12 *s;
        const uint32_t type = dim <= 3 ? 2 : dim == 8 ? 4 : 3;
        CHECK(create_image12(g, type, 1, 1, slices, 1, format, storage ? 4 : 0, samples, &s));
        v = malloc(sizeof(*v));
        if (!v) {
            black_surface_release12(g, s);
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        }
        *v = (ZeroView12){g->zero_views12, s, dim, format, storage};
        g->zero_views12 = v;
    }
    if (storage)
        CHECK(initialize_mips12(g, v->surface, 1, 0));
    else if (slices > 1)
        for (uint32_t layer = 0; layer < slices; ++layer)
            if (v->surface->layouts[layer] == VK_IMAGE_LAYOUT_UNDEFINED)
                CHECK(initialize_mips12(g, v->surface, 1, layer));
    *out = (Bound12){.surface = v->surface, .format = format,
        .sampler = {format, dim, 0, 1, 0, dim >= 9 ? 6 : 1,
                    storage ? VK_IMAGE_USAGE_STORAGE_BIT : VK_IMAGE_USAGE_SAMPLED_BIT, dim == 8 && storage}};
    return VK_SUCCESS;
}
