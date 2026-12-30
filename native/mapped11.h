#pragma once

// A discard can expose a fresh piece of coherent Vulkan memory to the
// program. Reuse the geometry retirement masks so an open command buffer
// and all submitted frames keep their bytes, even after buffer release.
enum { DIRECT_BLOCK11 = 1 << 20, DIRECT_UNIT11 = DIRECT_BLOCK11 / 64, DIRECT_LIMIT11 = 16 };

static int can_grow_direct11(const Gpu *g) {
    const struct Geometry *geo = g->geometry;
    return geo->direct_count11 < DIRECT_LIMIT11 && geo->allocations < GEOMETRY_CHUNKS &&
           geo->bytes <= GEOMETRY_BUDGET - DIRECT_BLOCK11;
}

static void link_direct11(Gpu *g, GeometryChunk *chunk, HostBuffer storage, uint64_t guest) {
    struct Geometry *geo = g->geometry;
    chunk->storage = storage;
    chunk->guest = guest;
    chunk->next = geo->direct11;
    geo->direct11 = chunk;
    ++geo->direct_count11;
    ++geo->allocations;
    geo->bytes += DIRECT_BLOCK11;
}

// Reached only on the dispatcher, with a new, exclusively owned reservation.
int black_gpu_place_geometry11(Gpu *g, uint64_t guest, void *host, uint64_t bytes) {
    if (!guest || !host || bytes != DIRECT_BLOCK11 || !g->geometry || !can_grow_direct11(g))
        return VK_ERROR_INITIALIZATION_FAILED;
    GeometryChunk *chunk = calloc(1, sizeof(*chunk) + 64 * sizeof(Page));
    if (!chunk)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    Heap12 *heap = NULL;
    int rc = black_host_place12(g, UPLOAD12, host, bytes, &heap);
    if (rc) {
        free(chunk);
        return rc;
    }
    // This heap stays live until device destruction. Return its reservation
    // via the same teardown path as parked D3D12 mappings.
    black_upload_park12(g, heap, guest);
    link_direct11(g, chunk, heap->storage, guest);
    return VK_SUCCESS;
}

static Page *direct_page11(Gpu *g, uint32_t size) {
    unsigned count = (size + DIRECT_UNIT11 - 1) / DIRECT_UNIT11;
    uint64_t mask = UINT64_MAX >> (64 - count);
    for (GeometryChunk *c = g->geometry->direct11; c; c = c->next) {
        uint64_t available = ~held_pages(g, c);
        while (available) {
            unsigned at = __builtin_ctzll(available);
            if (at + count > 64)
                break;
            uint64_t slices = mask << at;
            if ((available & slices) == slices) {
                c->live |= slices;
                Page *p = &c->pages[at];
                *p = (Page){.chunk = c, .offset = at * DIRECT_UNIT11, .slices = slices};
                p->storage.buffer = c->storage.buffer;
                p->storage.mapped = (uint8_t *)c->storage.mapped + p->offset;
                return p;
            }
            // Skip the first occupied unit and everything before it.
            unsigned stop = __builtin_ctzll(~available & slices);
            available &= ~(UINT64_MAX >> (63 - stop));
        }
    }
    return NULL;
}

// A zero address leaves the old page intact. Only a discard can drop
// previous contents. Even NO_OVERWRITE uses the mirror if the page is busy,
// since some programs overwrite indices they have already submitted.
uint64_t black_gpu_map_geometry11(Gpu *g, uint32_t id, int discard, uint64_t *need) {
    if (!g || !g->placed_align12 || g->pending)
        return 0;
    GeometryBuffer *b = geometry_buffer(g, id);
    if (!b || (b->bind & 0x88) || b->size > DIRECT_BLOCK11 || !b->page->chunk)
        return 0;
    Page *p = b->page;
    if (!p->chunk->guest || in_flight(g, p->used) || b->mirror) {
        if (!discard)
            return 0;
        p = direct_page11(g, b->size);
        if (!p) {
            if (need && can_grow_direct11(g))
                *need = DIRECT_BLOCK11;
            return 0;
        }
        release_geometry_page(g, b->page);
        free_mirror11(b);
        b->page = p;
    }
    p->index_generation = p->index_probe = p->read_end = 0;
    b->initialized = 1;
    b->content = b->version = ++g->geometry->version;
    return p->chunk->guest + p->offset;
}
