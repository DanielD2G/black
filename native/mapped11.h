#pragma once

// A discard can expose a fresh piece of coherent Vulkan memory to the
// program. Reuse the geometry retirement masks so an open command buffer
// and all submitted frames keep their bytes, even after buffer release.
enum { DIRECT_BLOCK11 = 1 << 20, DIRECT_UNIT11 = DIRECT_BLOCK11 / 64, DIRECT_MAX11 = 64 << 20 };

// Small reservations have 64 slices. A larger map gets one dedicated
// range rounded only to the guest allocation granularity.
static uint32_t direct_size11(uint32_t size) {
    return size <= DIRECT_BLOCK11 ? DIRECT_BLOCK11 : (size + 65535u) & ~65535u;
}

static int can_grow_direct11(const Gpu *g, uint64_t bytes) {
    const struct Geometry *geo = g->geometry;
    if (bytes < DIRECT_BLOCK11 || bytes > DIRECT_MAX11 || bytes % 65536 ||
        bytes > black_heap_limit12(g) || geo->retry_direct11 > g->frames ||
        geo->direct_count11 >= DIRECT_LIMIT11 || geo->allocations >= GEOMETRY_CHUNKS ||
        geo->bytes > GEOMETRY_BUDGET - bytes)
        return 0;
    // Optional large staging maps must leave room for ordinary geometry.
    // Count even idle ranges, which are still physically resident.
    if (bytes > DIRECT_BLOCK11) {
        for (GeometryChunk *c = geo->direct11; c; c = c->next)
            if (c->storage.size > DIRECT_BLOCK11)
                bytes += c->storage.size;
        if (bytes > GEOMETRY_BUDGET / 4)
            return 0;
    }
    return 1;
}

static void link_direct11(Gpu *g, GeometryChunk *chunk, Heap12 *heap, uint64_t guest) {
    struct Geometry *geo = g->geometry;
    chunk->backing11 = heap;
    chunk->storage = heap->storage;
    chunk->guest = guest;
    chunk->last_release11 = g->frames;
    chunk->next = geo->direct11;
    geo->direct11 = chunk;
    ++geo->direct_count11;
    ++geo->allocations;
    geo->bytes += chunk->storage.size;
}

// Release idle blocks before evicting unrelated guest pages. An open or
// submitted draw owns its slices even if the last COM handle is gone.
static int release_direct11(Gpu *g, int aged) {
    struct Geometry *geo = g->geometry;
    if (!geo || !geo->direct11 || g->parked12)
        return 0;
    int released = 0;
    GeometryChunk **link = &geo->direct11;
    while (*link && g->returned_count11 < DIRECT_LIMIT11) {
        GeometryChunk *c = *link;
        if (aged ? !aged_chunk11(g, c) : held_pages(g, c) != 0) {
            link = &c->next;
            continue;
        }
        *link = c->next;
        --geo->direct_count11;
        --geo->allocations;
        geo->bytes -= c->storage.size;
        if (aged)
            geo->aged_direct11 += c->storage.size;
        black_heap_release12(g, c->backing11);
        Pool12 *p = take_parked12(g, c->storage.size);
        if (p && !free_placed12(g, p))
            g->returned11[g->returned_count11++] = c->guest;
        free(c);
        released = 1;
        if (aged)
            return 1; // Normal retirement must not inhibit new placements.
    }
    if (released && geo->retry_direct11 < g->frames + 60)
        geo->retry_direct11 = g->frames + 60;
    return released;
}

static int trim_direct11(Gpu *g) {
    return release_direct11(g, 0);
}

// Reached only on the dispatcher, with a new, exclusively owned reservation.
int black_gpu_place_geometry11(Gpu *g, uint64_t guest, void *host, uint64_t bytes) {
    if (!guest || !host || !g->geometry || !can_grow_direct11(g, bytes))
        return VK_ERROR_INITIALIZATION_FAILED;
    unsigned pages = bytes == DIRECT_BLOCK11 ? 64 : 1;
    GeometryChunk *chunk = calloc(1, sizeof(*chunk) + pages * sizeof(Page));
    if (!chunk)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    Heap12 *heap = NULL;
    int rc = black_host_place12(g, UPLOAD12, host, bytes, &heap);
    if (rc) {
        // An advertised extension may still lack a suitable cached type.
        // Avoid reservation and driver retries on every Map.
        g->geometry->retry_direct11 = rc == VK_ERROR_FEATURE_NOT_PRESENT && bytes == DIRECT_BLOCK11 ?
                                      UINT64_MAX : g->frames + 60;
        free(chunk);
        return rc;
    }
    // On pressure or device destruction, return its reservation
    // via the same teardown path as parked D3D12 mappings.
    black_upload_park12(g, heap, guest);
    // placed_ready12 already cleared the entire new reservation.
    chunk->pristine11 = UINT64_MAX;
    link_direct11(g, chunk, heap, guest);
    return VK_SUCCESS;
}

static Page *direct_page11(Gpu *g, uint32_t size) {
    if (!size || size > DIRECT_MAX11)
        return NULL;
    if (size > DIRECT_BLOCK11) {
        GeometryChunk *best = NULL;
        for (GeometryChunk *c = g->geometry->direct11; c; c = c->next)
            if (c->storage.size >= size && (!best || c->storage.size < best->storage.size) && !held_pages(g, c))
                best = c;
        if (!best)
            return NULL;
        best->live = UINT64_MAX;
        Page *p = best->pages;
        *p = (Page){.chunk = best, .slices = UINT64_MAX};
        p->storage.buffer = best->storage.buffer;
        p->storage.mapped = best->storage.mapped;
        return p;
    }
    unsigned count = (size + DIRECT_UNIT11 - 1) / DIRECT_UNIT11;
    uint64_t mask = UINT64_MAX >> (64 - count);
    for (GeometryChunk *c = g->geometry->direct11; c; c = c->next) {
        if (c->storage.size != DIRECT_BLOCK11)
            continue;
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
    if (!g || !g->placed_align12 || g->pending || size < DIRECT_UNIT11 || size > DIRECT_MAX11 ||
        ensure_geometry(g))
        return VK_SUCCESS;
    // Do not evict a resident image to optimize an optional CPU allocation.
    struct Material *m = g->material;
    if (clear && m && (m->bytes > m->limit || size > m->limit - m->bytes))
        return VK_SUCCESS;
    Page *p = direct_page11(g, size);
    if (!p) {
        uint32_t bytes = direct_size11(size);
        if (can_grow_direct11(g, bytes))
            *need = bytes;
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
        if ((p->chunk->pristine11 & p->slices) != p->slices)
            memset(r->uniform.mapped, 0, size);
        r->initialized = 1;
    }
    *guest = p->chunk->guest + p->offset;
    g->geometry->mapped_stage11 += size;
    return VK_SUCCESS;
}

// A zero address leaves the old page intact. Only a discard can drop
// previous contents. Even NO_OVERWRITE uses the mirror if the page is busy,
// since some programs overwrite indices they have already submitted.
uint64_t black_gpu_map_geometry11(Gpu *g, uint32_t id, int discard, uint64_t *need) {
    if (!g || !g->placed_align12 || g->pending)
        return 0;
    GeometryBuffer *b = geometry_buffer(g, id);
    if (!b || (b->bind & 0x88) || b->size > DIRECT_MAX11 || !b->page->chunk)
        return 0;
    Page *p = b->page;
    if (!p->chunk->guest || in_flight(g, p->used) || b->mirror) {
        if (!discard)
            return 0;
        p = direct_page11(g, b->size);
        if (!p) {
            uint32_t bytes = direct_size11(b->size);
            if (need && can_grow_direct11(g, bytes))
                *need = bytes;
            return 0;
        }
        GeometryChunk *old = b->page->chunk;
        release_geometry_page(g, b->page);
        // A migrated dedicated buffer should not leave a second full
        // allocation behind. Keep it until its last GPU reader finishes.
        if (!old->guest && old->storage.size > DIRECT_BLOCK11 && !held_pages(g, old)) {
            GeometryChunk **link = &g->geometry->chunks[DEDICATED_GEOMETRY];
            while (*link && *link != old)
                link = &(*link)->next;
            if (*link)
                free_chunk(g, link);
        }
        free_mirror11(b);
        b->page = p;
    }
    p->index_generation = p->index_probe = p->read_end = 0;
    b->initialized = 1;
    b->content = b->version = ++g->geometry->version;
    g->geometry->mapped_geometry11 += b->size;
    return p->chunk->guest + p->offset;
}

static void trace_placed11(const Gpu *g) {
    const struct Geometry *geo = g->geometry;
    size_t total = 0, idle = 0;
    for (GeometryChunk *c = geo ? geo->direct11 : NULL; c; c = c->next) {
        total += c->storage.size;
        if (!held_pages(g, c))
            idle += c->storage.size;
    }
    size_t idle_geometry = 0;
    for (unsigned i = 0; geo && i <= DEDICATED_GEOMETRY; ++i)
        for (GeometryChunk *c = geo->chunks[i]; c; c = c->next)
            if (!held_pages(g, c))
                idle_geometry += c->storage.size;
    fprintf(stderr, "compat placed11 align=%" PRIu64 " reserved=%zu idle=%zu"
                    " stage_mapped=%" PRIu64 " geometry_mapped=%" PRIu64
                    " idle_geometry=%zu aged_direct=%" PRIu64 " aged_geometry=%" PRIu64 "\n",
            (uint64_t)g->placed_align12, total, idle, geo ? geo->mapped_stage11 : 0,
            geo ? geo->mapped_geometry11 : 0, idle_geometry, geo ? geo->aged_direct11 : 0,
            geo ? geo->aged_geometry11 : 0);
}
