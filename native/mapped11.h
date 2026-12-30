#pragma once

// A discard can expose a fresh piece of coherent Vulkan memory to the
// program. Reuse the geometry retirement masks so an open command buffer
// and all submitted frames keep their bytes, even after buffer release.
enum { DIRECT_BLOCK11 = 1 << 20, DIRECT_UNIT11 = DIRECT_BLOCK11 / 64 };

static int can_grow_direct11(const Gpu *g) {
    const struct Geometry *geo = g->geometry;
    return geo->retry_direct11 <= g->frames && geo->direct_count11 < DIRECT_LIMIT11 &&
           geo->allocations < GEOMETRY_CHUNKS && geo->bytes <= GEOMETRY_BUDGET - DIRECT_BLOCK11;
}

static void link_direct11(Gpu *g, GeometryChunk *chunk, Heap12 *heap, uint64_t guest) {
    struct Geometry *geo = g->geometry;
    chunk->backing11 = heap;
    chunk->storage = heap->storage;
    chunk->guest = guest;
    chunk->next = geo->direct11;
    geo->direct11 = chunk;
    ++geo->direct_count11;
    ++geo->allocations;
    geo->bytes += DIRECT_BLOCK11;
}

// Release idle blocks before evicting unrelated guest pages. An open or
// submitted draw owns its slices even if the last COM handle is gone.
static int trim_direct11(Gpu *g) {
    struct Geometry *geo = g->geometry;
    if (!geo || !geo->direct11 || g->parked12)
        return 0;
    int released = 0;
    GeometryChunk **link = &geo->direct11;
    while (*link && g->returned_count11 < DIRECT_LIMIT11) {
        GeometryChunk *c = *link;
        if (held_pages(g, c)) {
            link = &c->next;
            continue;
        }
        *link = c->next;
        --geo->direct_count11;
        --geo->allocations;
        geo->bytes -= DIRECT_BLOCK11;
        black_heap_release12(g, c->backing11);
        Pool12 *p = take_parked12(g, DIRECT_BLOCK11);
        if (p && !free_placed12(g, p))
            g->returned11[g->returned_count11++] = c->guest;
        free(c);
        released = 1;
    }
    if (released && geo->retry_direct11 < g->frames + 60)
        geo->retry_direct11 = g->frames + 60;
    return released;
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
        // An advertised extension may still lack a suitable cached type.
        // Avoid reservation and driver retries on every Map.
        g->geometry->retry_direct11 = rc == VK_ERROR_FEATURE_NOT_PRESENT ? UINT64_MAX : g->frames + 60;
        free(chunk);
        return rc;
    }
    // On pressure or device destruction, return its reservation
    // via the same teardown path as parked D3D12 mappings.
    black_upload_park12(g, heap, guest);
    link_direct11(g, chunk, heap, guest);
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

static void release_stage_page11(Gpu *g, Resource *r) {
    r->stage_page11->used = r->referenced;
    release_geometry_page(g, r->stage_page11);
}

// A staging texture can live in an unoccupied slice. Zero a new CPU
// mapping before exposing it. A full GPU readback overwrites every byte.
// Zero in both outputs leaves the ordinary staging path available. Only the
// dispatcher can supply a new reservation when the pool needs to grow.
int black_gpu_map_stage11(Gpu *g, uint32_t id, uint32_t size, int clear, uint64_t *guest, uint64_t *need) {
    *guest = *need = 0;
    if (!g || !g->placed_align12 || g->pending || size < DIRECT_UNIT11 || size > DIRECT_BLOCK11 ||
        ensure_geometry(g))
        return VK_SUCCESS;
    // Do not evict a resident image to optimize an optional CPU allocation.
    struct Material *m = g->material;
    if (clear && m && (m->bytes > m->limit || size > m->limit - m->bytes))
        return VK_SUCCESS;
    Page *p = direct_page11(g, size);
    if (!p) {
        if (can_grow_direct11(g))
            *need = DIRECT_BLOCK11;
        return VK_SUCCESS;
    }
    Resource *r;
    ResourceKey key = {.kind = STAGING_BUFFER, .width = size};
    int rc = resource(g, id, key, size, &r);
    if (rc) {
        release_geometry_page(g, p);
        return rc;
    }
    // A cached separate buffer has already passed its fence.
    if (r->uniform.buffer)
        free_host_buffer(g, &r->uniform);
    r->uniform = p->storage;
    r->uniform.size = size;
    r->uniform_offset = p->offset;
    r->stage_page11 = p;
    if (clear) {
        memset(r->uniform.mapped, 0, size);
        r->initialized = 1;
    }
    *guest = p->chunk->guest + p->offset;
    return VK_SUCCESS;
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
