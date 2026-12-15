#pragma once

enum { STREAMS = 16, GEOMETRY_BUFFERS = 8192, GEOMETRY_CHUNKS = 768, INDEX_RANGES = 256,
       DEDICATED_GEOMETRY = 13 };
enum { INDEX_RANGE_ERROR = -20001, INDEX_VALUE_ERROR = -20002, VERTEX_RANGE_ERROR = -20003 };
typedef struct {
    uint32_t id, offset, stride;
} Stream;
typedef struct {
    uint32_t id, offset, format;
    int32_t base;
} Index;

typedef struct Page {
    HostBuffer storage;
    uint64_t used;
    uint32_t read_end;
    uint32_t offset;
    struct GeometryChunk *chunk;
} Page;

typedef struct GeometryChunk {
    HostBuffer storage;
    size_t stride;
    uint64_t mask, live, retired, batch;
    struct GeometryChunk *next;
    Page pages[];
} GeometryChunk;

typedef struct {
    Page *page;
    uint32_t size, bind, initialized;
    uint64_t version;
} GeometryBuffer;

typedef struct {
    uint64_t version;
    uint32_t start, count, width, min, max;
} IndexRange;

typedef struct {
    VkBuffer buffer;
    uint32_t offset;
} Bound;

struct Geometry {
    GeometryBuffer buffers[GEOMETRY_BUFFERS];
    struct {
        Page page;
        GeometryBuffer buffer;
        uint32_t begin;
    } local[STREAMS + 1];
    IndexRange local_indices;
    GeometryChunk *chunks[DEDICATED_GEOMETRY + 1];
    uint32_t next_free;
    size_t bytes;
    unsigned allocations;
    uint64_t version;
    IndexRange ranges[INDEX_RANGES];
    struct {
        Bound vertices[STREAMS], indices;
        uint32_t format;
        VkViewport viewport;
    } current;
};

static void free_chunk(Gpu *g, GeometryChunk **link) {
    GeometryChunk *chunk = *link;
    *link = chunk->next;
    g->geometry->bytes -= chunk->storage.size;
    --g->geometry->allocations;
    free_host_buffer(g->device, &chunk->storage);
    free(chunk);
}

static void free_geometry(Gpu *g) {
    if (g->geometry) {
        for (unsigned i = 0; i <= DEDICATED_GEOMETRY; ++i) {
            GeometryChunk **head = &g->geometry->chunks[i];
            while (*head)
                free_chunk(g, head);
        }
        free(g->geometry);
    }
}

static uint64_t held_pages(const Gpu *g, const GeometryChunk *chunk) {
    return chunk->live | (g->recording && chunk->batch == g->batch ? chunk->retired : 0);
}

static void release_geometry_page(Gpu *g, Page *page) {
    GeometryChunk *chunk = page->chunk;
    uint64_t bit = UINT64_C(1) << (page - chunk->pages);
    chunk->live &= ~bit;
    // A released slice can still be referenced by draws in the current command buffer.
    if (g->recording && page->used == g->batch) {
        if (chunk->batch != g->batch) {
            chunk->retired = 0;
            chunk->batch = g->batch;
        }
        chunk->retired |= bit;
    }
}

static int geometry_page(Gpu *g, size_t size, Page **out) {
    struct Geometry *geo = g->geometry;
    // Power-of-two slices from 64 bytes through 256 KiB share a backing buffer.
    unsigned bin = size <= 64 ? 0 : 32u - __builtin_clz((unsigned)size - 1) - 6;
    if (bin > DEDICATED_GEOMETRY)
        bin = DEDICATED_GEOMETRY;
    size_t stride = bin == DEDICATED_GEOMETRY ? size : (size_t)64 << bin;
    GeometryChunk *best = NULL;
    uint64_t available = 0;
    for (GeometryChunk *c = geo->chunks[bin]; c; c = c->next) {
        uint64_t free_slots = c->mask & ~held_pages(g, c);
        if (free_slots && c->stride >= stride && (!best || c->stride < best->stride)) {
            best = c;
            available = free_slots;
            if (c->stride == stride)
                break;
        }
    }
    if (!best) {
        const size_t limit = 256u << 20;
        for (unsigned i = 0; i <= DEDICATED_GEOMETRY &&
                (geo->bytes + stride > limit || geo->allocations == GEOMETRY_CHUNKS); ++i) {
            GeometryChunk **link = &geo->chunks[i];
            while (*link && (geo->bytes + stride > limit || geo->allocations == GEOMETRY_CHUNKS)) {
                if (!held_pages(g, *link))
                    free_chunk(g, link);
                else
                    link = &(*link)->next;
            }
        }
        if (geo->bytes + stride > limit || geo->allocations == GEOMETRY_CHUNKS)
            return VK_ERROR_OUT_OF_DEVICE_MEMORY;
        size_t count = bin == DEDICATED_GEOMETRY ? 1 : (1u << 20) / stride;
        if (count > 64)
            count = 64;
        if (count > (limit - geo->bytes) / stride)
            count = (limit - geo->bytes) / stride;
        best = calloc(1, sizeof(*best) + count * sizeof(Page));
        if (!best)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        int rc = host_buffer(g, &best->storage, count * stride,
                             VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT |
                             VK_BUFFER_USAGE_TRANSFER_SRC_BIT);
        if (rc) {
            free_host_buffer(g->device, &best->storage);
            free(best);
            return rc;
        }
        best->next = geo->chunks[bin];
        geo->chunks[bin] = best;
        ++geo->allocations;
        geo->bytes += best->storage.size;
        best->stride = stride;
        best->mask = available = UINT64_MAX >> (64 - count);
    }
    unsigned index = __builtin_ctzll(available);
    best->live |= UINT64_C(1) << index;
    Page *page = &best->pages[index];
    page->chunk = best;
    page->offset = index * best->stride;
    page->storage.buffer = best->storage.buffer;
    page->storage.mapped = (uint8_t *)best->storage.mapped + page->offset;
    page->read_end = 0;
    page->used = 0;
    *out = page;
    return VK_SUCCESS;
}

static int ensure_geometry(Gpu *g) {
    if (!g->geometry)
        g->geometry = calloc(1, sizeof(struct Geometry));
    return g->geometry ? VK_SUCCESS : VK_ERROR_OUT_OF_HOST_MEMORY;
}

static GeometryBuffer *geometry_buffer(Gpu *g, uint32_t id) {
    if (!g->geometry || !id || id > GEOMETRY_BUFFERS)
        return NULL;
    GeometryBuffer *b = &g->geometry->buffers[id - 1];
    return b->page ? b : NULL;
}

int black_gpu_buffer_create(Gpu *g, uint32_t bind, uint32_t size, const void *initial, uint32_t *out) {
    if (!out || !bind || bind > 3 || !size || size > (64u << 20) || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    struct Geometry *geo = g->geometry;
    uint32_t slot = geo->next_free;
    while (slot < GEOMETRY_BUFFERS && geo->buffers[slot].page)
        ++slot;
    if (slot == GEOMETRY_BUFFERS)
        return VK_ERROR_TOO_MANY_OBJECTS;
    GeometryBuffer *b = &geo->buffers[slot];
    CHECK(geometry_page(g, size, &b->page));
    b->size = size;
    b->bind = bind;
    b->version = ++geo->version;
    b->initialized = initial != NULL;
    if (initial)
        memcpy(b->page->storage.mapped, initial, size);
    geo->next_free = slot + 1;
    *out = slot + 1;
    return VK_SUCCESS;
}

int black_gpu_buffer_update(Gpu *g, uint32_t id, uint32_t offset, const void *src, uint32_t size) {
    GeometryBuffer *b = geometry_buffer(g, id);
    if (!src || !b || !size || offset > b->size || size > b->size - offset || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!g->recording || b->page->used != g->batch) {
        b->page->read_end = 0;
    } else if (offset < b->page->read_end) {
        // Preserve recorded draws, including their validated indices. Appends can stay in place.
        Page *old = b->page;
        CHECK(geometry_page(g, b->size, &b->page));
        if (size != b->size)
            memcpy(b->page->storage.mapped, old->storage.mapped, b->size);
        release_geometry_page(g, old);
    }
    if (!b->initialized && size != b->size)
        memset(b->page->storage.mapped, 0, b->size);
    memcpy((uint8_t *)b->page->storage.mapped + offset, src, size);
    b->initialized = 1;
    b->version = ++g->geometry->version;
    return VK_SUCCESS;
}

void black_gpu_buffer_release(Gpu *g, uint32_t id) {
    GeometryBuffer *b = geometry_buffer(g, id);
    if (b) {
        release_geometry_page(g, b->page);
        if (g->geometry->next_free >= id)
            g->geometry->next_free = id - 1;
        b->page = NULL;
    }
}

static int upload_buffer(Gpu *g, uint32_t id, uint32_t capacity, GeometryBuffer **out) {
    if (!id || id > GEOMETRY_BUFFERS || !capacity || capacity > (64u << 20) || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    GeometryBuffer *b = &g->geometry->buffers[id - 1];
    if (!b->page) {
        CHECK(geometry_page(g, capacity, &b->page));
        b->size = capacity;
        b->bind = 3;
        b->initialized = 1;
    }
    if (b->size != capacity)
        return VK_ERROR_INITIALIZATION_FAILED;
    b->version = ++g->geometry->version;
    *out = b;
    return VK_SUCCESS;
}

int black_gpu_upload_geometry(Gpu *g, uint32_t id, uint32_t capacity, const uint8_t *src,
                              uint32_t offset, uint32_t size) {
    if (!src || !size || offset > capacity || size > capacity - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    GeometryBuffer *b;
    CHECK(upload_buffer(g, id, capacity, &b));
    memcpy((uint8_t *)b->page->storage.mapped + offset, src, size);
    return VK_SUCCESS;
}

// D3D12 heap views borrow their VkBuffer. They never enter the owned page pool.
static GeometryBuffer *input_buffer(Gpu *g, uint32_t id, uint32_t slot, uint32_t offset) {
    if (id != UINT32_MAX)
        return geometry_buffer(g, id);
    if (offset < g->geometry->local[slot].begin)
        return NULL;
    return &g->geometry->local[slot].buffer;
}

static int index_bounds(Gpu *g, const Index *index, uint32_t first, uint32_t count, uint32_t *last) {
    GeometryBuffer *b = input_buffer(g, index->id, STREAMS, index->offset);
    uint32_t width = index->format == 57 ? 2 : index->format == 42 ? 4 : 0;
    if (!b || !b->initialized || !(b->bind & 2) || !width || index->offset % width ||
        index->offset >= b->size || (uint64_t)first + count > (b->size - index->offset) / width)
        return INDEX_RANGE_ERROR;
    uint32_t start = index->offset + first * width;
    uint32_t key = (uint32_t)b->version * 2654435761u ^ (start >> 1) ^ (count * 31u) ^ width;
    IndexRange *r = &g->geometry->ranges[key % INDEX_RANGES];
    if (index->id == UINT32_MAX) {
        r = &g->geometry->local_indices;
        if (r->start != start || r->count != count || r->width != width || r->min > r->max)
            return INDEX_RANGE_ERROR;
    } else if (r->version != b->version || r->start != start || r->count != count || r->width != width) {
        const uint8_t *data = (const uint8_t *)b->page->storage.mapped + start;
        uint32_t lo = UINT32_MAX, hi = 0;
        if (width == 2) {
            for (uint32_t i = 0; i < count; ++i) {
                uint16_t v;
                memcpy(&v, data + i * 2, sizeof(v));
                lo = v < lo ? v : lo;
                hi = v > hi ? v : hi;
            }
        } else {
            for (uint32_t i = 0; i < count; ++i) {
                uint32_t v;
                memcpy(&v, data + i * 4, sizeof(v));
                lo = v < lo ? v : lo;
                hi = v > hi ? v : hi;
            }
        }
        *r = (IndexRange){b->version, start, count, width, lo, hi};
    }
    // fullDrawIndexUint32 is not enabled on the device.
    if (r->max > 0xffffff || (int64_t)r->min + index->base < 0)
        return INDEX_VALUE_ERROR;
    if (index->id != UINT32_MAX && start + count * width > b->page->read_end)
        b->page->read_end = start + count * width;
    *last = (uint32_t)((int64_t)r->max + index->base);
    return VK_SUCCESS;
}

static int geometry_bounds(Gpu *g, const Stream streams[STREAMS], const uint32_t *strides,
                           const uint32_t *widths, uint32_t slots, uint32_t first, uint32_t count,
                           const Index *index, const uint32_t *limits, const uint32_t *rates,
                           uint32_t instance_start, uint32_t instances) {
    if (!g->geometry || !streams || !count)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t last;
    if (index) {
        CHECK(index_bounds(g, index, first, count, &last));
    } else {
        if (count - 1 > UINT32_MAX - first)
            return VK_ERROR_INITIALIZATION_FAILED;
        last = first + count - 1;
    }
    for (uint32_t mask = slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        const Stream *s = &streams[i];
        GeometryBuffer *b = input_buffer(g, s->id, i, s->offset);
        uint32_t element = last;
        if (rates[i])
            element = instance_start + (rates[i] == 1 ? instances - 1 : (instances - 1) / rates[i]);
        uint64_t end = (uint64_t)s->offset + (uint64_t)element * s->stride + widths[i];
        if (!b || !b->initialized || !(b->bind & 1) || s->offset % 4 || s->stride != strides[i] ||
            end > b->size || (limits && end > limits[i]))
            return VERTEX_RANGE_ERROR;
        if (s->id != UINT32_MAX && end > b->page->read_end)
            b->page->read_end = (uint32_t)end;
    }
    return VK_SUCCESS;
}

static void bind_geometry(Gpu *g, const float *viewport, const Stream streams[STREAMS], uint32_t slots,
                          const Index *index, uint32_t instance_slots, uint32_t instance_start) {
    struct Geometry *geo = g->geometry;
    if (memcmp(&geo->current.viewport, viewport, sizeof(VkViewport))) {
        memcpy(&geo->current.viewport, viewport, sizeof(VkViewport));
        vkCmdSetViewport(g->cmd, 0, 1, &geo->current.viewport);
    }
    for (uint32_t mask = slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        const Stream *s = &streams[i];
        Page *page = input_buffer(g, s->id, i, s->offset)->page;
        page->used = g->batch;
        Bound *current = &geo->current.vertices[i];
        uint32_t offset = page->offset + s->offset;
        if (instance_slots & (1u << i))
            offset += instance_start * s->stride;
        if (current->buffer != page->storage.buffer || current->offset != offset) {
            *current = (Bound){page->storage.buffer, offset};
            VkDeviceSize start = offset;
            vkCmdBindVertexBuffers(g->cmd, i, 1, &current->buffer, &start);
        }
    }
    if (index) {
        Page *page = input_buffer(g, index->id, STREAMS, index->offset)->page;
        page->used = g->batch;
        Bound *current = &geo->current.indices;
        uint32_t offset = page->offset + index->offset;
        if (current->buffer != page->storage.buffer || current->offset != offset ||
            geo->current.format != index->format) {
            *current = (Bound){page->storage.buffer, offset};
            geo->current.format = index->format;
            vkCmdBindIndexBuffer(g->cmd, current->buffer, offset,
                                 index->format == 57 ? VK_INDEX_TYPE_UINT16 : VK_INDEX_TYPE_UINT32);
        }
    }
}
