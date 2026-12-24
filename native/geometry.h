#pragma once

enum { STREAMS = 16, GEOMETRY_BUFFERS = 8192, GEOMETRY_CHUNKS = 768, INDEX_RANGES = 4096,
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
    uint64_t mask, live;
    // Released slices that the batches in flight still use.
    struct { uint64_t slices, batch; } retired[HELD12 + 1];
    struct GeometryChunk *next;
    Page pages[];
} GeometryChunk;

typedef struct {
    Page *page;
    uint32_t size, bind, initialized, shader_written;
    uint32_t held;           // How much of a D3D12 upload buffer the page has, from its start.
    uint64_t wanted;         // The last batch that uploaded it.
    uint64_t version;
    uint64_t content;        // Like the version, but filling a part that nothing read keeps it.
    struct Mirror11 *mirror; // Where a D3D11 program writes it, once it did.
} GeometryBuffer;

typedef struct {
    uint64_t version;
    uint32_t start, count, width, min, max;
    uint64_t content; // Of the values themselves.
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
    // Slots whose draw reads past its Direct3D 12 view, where the view ends
    // and where the reads do. Only those slots have the last two.
    uint32_t short12, ends12[STREAMS];
    uint64_t reads12[STREAMS];
    GeometryChunk *chunks[DEDICATED_GEOMETRY + 1];
    uint32_t next_free;
    size_t bytes;
    unsigned allocations;
    uint64_t version;
    IndexRange ranges[INDEX_RANGES];
};

// What a command buffer has bound. Each thread that records has its own.
typedef struct {
    VkCommandBuffer cmd;
    uint64_t batch;
    VkPipeline pipeline;
    unsigned part11; // Of the pipeline, when it is a primed one.
    int static_cull; // The pipelines bring their cull mode and front face.
    uint32_t cull, ccw, topology12, stencil_masks_ref, pipelines;
    float factors[4];
    VkRect2D scissor;
    VkViewport viewport;
    Bound vertices[STREAMS], indices;
    int loose, stepped; // Whether the pipeline takes its strides from the draw, and whether any did.
    uint32_t strides[STREAMS]; // Plus one.
    uint32_t format;
    // Only D3D11 remembers its descriptor set here.
    VkDescriptorSet set;
    VkPipelineLayout layout;
    uint32_t offsets[MAX_BINDINGS];
    uint32_t exam, examined; // See gpu_exam.
} Recorder;

static void use_viewport(Recorder *r, const float *viewport) {
    if (memcmp(&r->viewport, viewport, sizeof(r->viewport))) {
        memcpy(&r->viewport, viewport, sizeof(r->viewport));
        vkCmdSetViewport(r->cmd, 0, 1, &r->viewport);
    }
}

static void use_scissor(Recorder *r, const VkRect2D *scissor) {
    if (memcmp(scissor, &r->scissor, sizeof(*scissor))) {
        r->scissor = *scissor;
        vkCmdSetScissor(r->cmd, 0, 1, scissor);
    }
}

static void use_vertices(Recorder *r, unsigned slot, Bound next) {
    Bound *bound = &r->vertices[slot];
    if (bound->buffer != next.buffer || bound->offset != next.offset) {
        *bound = next;
        VkDeviceSize start = next.buffer ? next.offset : 0;
        vkCmdBindVertexBuffers(r->cmd, slot, 1, &bound->buffer, &start);
    }
}

// Binding a pipeline that has its own strides forgets those of the recorder.
static void use_loose_vertices(const Gpu *g, Recorder *r, unsigned slot, Bound next, uint32_t stride) {
    Bound *bound = &r->vertices[slot];
    if (bound->buffer != next.buffer || bound->offset != next.offset || r->strides[slot] != stride + 1) {
        *bound = next;
        r->strides[slot] = stride + 1;
        r->stepped = 1;
        VkDeviceSize start = next.buffer ? next.offset : 0, step = stride;
        g->tiles.vertices(r->cmd, slot, 1, &bound->buffer, &start, NULL, &step);
    }
}

static void use_stream(const Gpu *g, Recorder *r, unsigned slot, Bound next, uint32_t stride) {
    if (r->loose)
        use_loose_vertices(g, r, slot, next, stride);
    else
        use_vertices(r, slot, next);
}

static void use_indices(Recorder *r, Bound next, uint32_t format) {
    if (r->indices.buffer != next.buffer || r->indices.offset != next.offset || r->format != format) {
        r->indices = next;
        r->format = format;
        vkCmdBindIndexBuffer(r->cmd, next.buffer, next.offset,
                             format == 57 ? VK_INDEX_TYPE_UINT16 : VK_INDEX_TYPE_UINT32);
    }
}

static void free_chunk(Gpu *g, GeometryChunk **link) {
    ++g->draw_epoch;
    GeometryChunk *chunk = *link;
    *link = chunk->next;
    g->geometry->bytes -= chunk->storage.size;
    --g->geometry->allocations;
    free_host_buffer(g, &chunk->storage);
    free(chunk);
}

static void free_geometry(Gpu *g) {
    if (g->geometry) {
        for (unsigned i = 0; i < GEOMETRY_BUFFERS; ++i)
            free(g->geometry->buffers[i].mirror);
        for (unsigned i = 0; i <= DEDICATED_GEOMETRY; ++i) {
            GeometryChunk **head = &g->geometry->chunks[i];
            while (*head)
                free_chunk(g, head);
        }
        free(g->geometry);
    }
}

static uint64_t held_pages(const Gpu *g, const GeometryChunk *chunk) {
    uint64_t held = chunk->live;
    for (unsigned i = 0; i <= HELD12; ++i)
        if (in_flight(g, chunk->retired[i].batch))
            held |= chunk->retired[i].slices;
    return held;
}

static void release_geometry_page(Gpu *g, Page *page) {
    GeometryChunk *chunk = page->chunk;
    uint64_t bit = UINT64_C(1) << (page - chunk->pages);
    chunk->live &= ~bit;
    // Recorded or submitted draws can still read a released slice.
    if (in_flight(g, page->used)) {
        unsigned at = 0;
        while (at <= HELD12 && chunk->retired[at].batch != page->used)
            ++at;
        // No more batches than entries can be in flight, so one of them is over.
        for (unsigned i = 0; at > HELD12; ++i)
            if (i == HELD12 || !in_flight(g, chunk->retired[i].batch)) {
                chunk->retired[at = i].batch = page->used;
                chunk->retired[i].slices = 0;
            }
        chunk->retired[at].slices |= bit;
    }
}

static uint32_t held_bytes(const GeometryBuffer *b) { return b->held ? b->held : b->size; }

// The batch that commands recorded now go in.
static uint64_t open_batch(const Gpu *g) { return g->batch + !g->recording; }

static void drop_upload12(Gpu *g, GeometryBuffer *b) {
    ++g->draw_epoch;
    release_geometry_page(g, b->page);
    b->page = NULL;
    b->held = 0;
}

static void trim_geometry(Gpu *g, size_t stride, size_t limit) {
    struct Geometry *geo = g->geometry;
    for (unsigned i = 0; i <= DEDICATED_GEOMETRY; ++i) {
        GeometryChunk **link = &geo->chunks[i];
        while (*link && (geo->bytes + stride > limit || geo->allocations == GEOMETRY_CHUNKS)) {
            if (!held_pages(g, *link))
                free_chunk(g, link);
            else
                link = &(*link)->next;
        }
    }
}

enum { GEOMETRY_BUDGET = 256 << 20, GEOMETRY_LIMIT12 = 1 << 30 };

// Past the budget the pool gives back what nobody holds, and then grows up to `limit`.
static int geometry_page(Gpu *g, size_t size, size_t limit, Page **out) {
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
        trim_geometry(g, stride, GEOMETRY_BUDGET);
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
                             VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT |
                             VK_BUFFER_USAGE_TRANSFER_SRC_BIT);
        if (rc) {
            free_host_buffer(g, &best->storage);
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
    uint32_t shader = bind & 0x88;
    if (!out || !(bind & 3) || bind & ~0x8bu || !size || size > (64u << 20) || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    // A slice starts at a multiple of its power-of-two size, 64 bytes at least.
    if (shader && (size % 4 || g->adapter->limits.minStorageBufferOffsetAlignment > 64 ||
                   size > g->adapter->limits.maxStorageBufferRange))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    CHECK(ensure_geometry(g));
    struct Geometry *geo = g->geometry;
    uint32_t slot = geo->next_free;
    while (slot < GEOMETRY_BUFFERS && geo->buffers[slot].page)
        ++slot;
    if (slot == GEOMETRY_BUFFERS)
        return VK_ERROR_TOO_MANY_OBJECTS;
    GeometryBuffer *b = &geo->buffers[slot];
    CHECK(geometry_page(g, size, GEOMETRY_BUDGET, &b->page));
    b->size = size;
    b->bind = bind;
    b->shader_written = 0;
    b->content = b->version = ++geo->version;
    b->initialized = initial != NULL;
    if (initial) {
        memcpy(b->page->storage.mapped, initial, size);
        g->stats.frame.upload_bytes += size;
    } else if (shader) {
        memset(b->page->storage.mapped, 0, size);
        b->initialized = 1;
    }
    geo->next_free = slot + 1;
    *out = slot + 1;
    return VK_SUCCESS;
}

static void forget_sources11(Gpu *g);

// Shaders can write this buffer, so the copy takes its place among the commands.
static int update_shared11(Gpu *g, GeometryBuffer *b, uint32_t offset, const void *src, uint32_t size) {
    CHECK(begin(g));
    b->page->used = g->batch;
    Upload *u;
    CHECK(upload_space(g, size, 4, &u));
    memcpy((uint8_t *)u->staging.mapped + u->cursor, src, size);
    VkBufferCopy copy = {u->cursor, b->page->offset + offset, size};
    u->cursor += size;
    end_draw(g);
    VkPipelineStageFlags stages = VK_PIPELINE_STAGE_VERTEX_INPUT_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT |
                                  g->adapter->shader_stages;
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                               .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT,
                               .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT};
    vkCmdPipelineBarrier(g->cmd, stages, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 1, &barrier, 0, NULL, 0, NULL);
    vkCmdCopyBuffer(g->cmd, u->staging.buffer, b->page->storage.buffer, 1, &copy);
    barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier.dstAccessMask = VK_ACCESS_VERTEX_ATTRIBUTE_READ_BIT | VK_ACCESS_INDEX_READ_BIT |
                            VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, stages, 0, 1, &barrier, 0, NULL, 0, NULL);
    b->content = b->version = ++g->geometry->version;
    forget_sources11(g);
    return VK_SUCCESS;
}

// Views name this buffer, not its page. A shared buffer therefore never moves.
static int geometry_range11(Gpu *g, uint32_t id, uint32_t bind, VkDescriptorBufferInfo *out) {
    GeometryBuffer *b = geometry_buffer(g, id);
    if (!b || !(b->bind & bind))
        return 0;
    *out = (VkDescriptorBufferInfo){b->page->storage.buffer, b->page->offset, b->size};
    return 1;
}

int black_gpu_geometry_view11(Gpu *g, uint32_t id, uint32_t buffer, uint32_t offset, uint32_t size) {
    GeometryBuffer *b = geometry_buffer(g, buffer);
    if (!b || !(b->bind & 0x88) || !size || (offset | size) % 4 || offset > b->size ||
        size > b->size - offset || offset % g->adapter->limits.minStorageBufferOffsetAlignment)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(material(g));
    Resource *r;
    CHECK(resource(g, id, (ResourceKey){.kind = GEOMETRY_ALIAS11}, 0, &r));
    r->source = buffer;
    r->raw.offset = offset;
    r->raw.bytes = size;
    return VK_SUCCESS;
}

int black_gpu_buffer_update(Gpu *g, uint32_t id, uint32_t offset, const void *src, uint32_t size) {
    GeometryBuffer *b = geometry_buffer(g, id);
    if (!src || !b || !size || offset > b->size || size > b->size - offset || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (b->bind & 0x88 && in_flight(g, b->page->used)) {
        g->stats.frame.upload_bytes += size;
        return update_shared11(g, b, offset, src, size);
    }
    if (!in_flight(g, b->page->used)) {
        b->page->read_end = 0;
    } else if (offset < b->page->read_end) {
        // Preserve recorded draws, including their validated indices. Appends can stay in place.
        Page *old = b->page;
        CHECK(geometry_page(g, b->size, GEOMETRY_BUDGET, &b->page));
        if (size != b->size)
            memcpy(b->page->storage.mapped, old->storage.mapped, b->size);
        release_geometry_page(g, old);
    }
    if (!b->initialized && size != b->size)
        memset(b->page->storage.mapped, 0, b->size);
    g->stats.frame.upload_bytes += size;
    memcpy((uint8_t *)b->page->storage.mapped + offset, src, size);
    b->initialized = 1;
    b->content = b->version = ++g->geometry->version;
    return VK_SUCCESS;
}

#include "mirror11.h"

void black_gpu_buffer_release(Gpu *g, uint32_t id) {
    GeometryBuffer *b = geometry_buffer(g, id);
    if (b) {
        free_mirror11(b);
        release_geometry_page(g, b->page);
        if (g->geometry->next_free >= id)
            g->geometry->next_free = id - 1;
        b->page = NULL;
        b->held = 0;
    }
}

static int upload_buffer(Gpu *g, uint32_t id, uint32_t capacity, GeometryBuffer **out) {
    if (!id || id > GEOMETRY_BUFFERS || !capacity || capacity > (64u << 20) || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    GeometryBuffer *b = &g->geometry->buffers[id - 1];
    if (!b->page) {
        CHECK(geometry_page(g, capacity, GEOMETRY_BUDGET, &b->page));
        b->size = capacity;
        b->bind = 3;
        b->initialized = 1;
    }
    if (b->size != capacity)
        return VK_ERROR_INITIALIZATION_FAILED;
    b->content = b->version = ++g->geometry->version;
    *out = b;
    return VK_SUCCESS;
}

// Direct3D 12 programs write their geometry into upload heaps far larger than
// what a list reads. `end` is where the reads of this list end. `*fresh` is one
// if the page lacks what earlier lists uploaded.
int black_gpu_hold_upload12(Gpu *g, uint32_t id, uint32_t capacity, uint32_t end, int *fresh) {
    if (!id || id > GEOMETRY_BUFFERS || !end || end > capacity || capacity > (64u << 20) || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    GeometryBuffer *b = &g->geometry->buffers[id - 1];
    if (b->page && b->size != capacity)
        return VK_ERROR_INITIALIZATION_FAILED;
    *fresh = !b->page || held_bytes(b) < end;
    const int recent = b->page && b->wanted == open_batch(g);
    b->wanted = open_batch(g);
    if (!*fresh)
        return VK_SUCCESS;
    // The element at the end of a view can go on for a stride of 2048 bytes. Some
    // more room keeps a list that reads a little further each time from moving.
    uint32_t held = end + 2048, step = 1u << (31 - __builtin_clz(held));
    if (held > 256 << 10)
        step /= 4;
    held = (held + step - 1) / step * step;
    if (held > capacity)
        held = capacity;
    if (b->page && !recent)
        drop_upload12(g, b);
    if (g->geometry->bytes + held > GEOMETRY_BUDGET || g->geometry->allocations == GEOMETRY_CHUNKS)
        // Every list uploads what it reads, so nobody misses the older copies.
        for (unsigned i = 0; i < GEOMETRY_BUFFERS; ++i) {
            GeometryBuffer *old = &g->geometry->buffers[i];
            if (old->page && old->held && old->wanted != open_batch(g))
                drop_upload12(g, old);
        }
    Page *page;
    CHECK(geometry_page(g, held, GEOMETRY_LIMIT12, &page));
    if (b->page) {
        // A list of this batch may still have to draw what it uploaded.
        memcpy(page->storage.mapped, b->page->storage.mapped, held_bytes(b));
        drop_upload12(g, b);
    }
    b->page = page;
    b->size = capacity;
    b->held = held;
    b->bind = 3;
    b->initialized = 1;
    b->content = b->version = ++g->geometry->version;
    return VK_SUCCESS;
}

int black_gpu_upload_geometry(Gpu *g, uint32_t id, uint32_t capacity, const uint8_t *src,
                              uint32_t offset, uint32_t size) {
    if (!src || !size || offset > capacity || size > capacity - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    GeometryBuffer *b;
    CHECK(upload_buffer(g, id, capacity, &b));
    if (offset + size > held_bytes(b))
        return VK_ERROR_INITIALIZATION_FAILED;
    g->stats.frame.upload_bytes += size;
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

static uint64_t sign_mix11(uint64_t h, uint64_t w) {
    h = (h ^ w) * UINT64_C(0x9e3779b97f4a7c15);
    return h ^ h >> 32;
}

static uint64_t sign_bytes11(uint64_t h, const uint8_t *bytes, size_t size) {
    // A processor has the next products under way before the first is ready.
    uint64_t w, part[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    if (size >= sizeof(part)) {
        for (; size >= sizeof(part); bytes += sizeof(part), size -= sizeof(part)) {
            for (unsigned i = 0; i < 8; ++i) {
                memcpy(&w, bytes + i * sizeof(w), sizeof(w));
                part[i] = sign_mix11(part[i], w);
            }
        }
        for (unsigned i = 0; i < 8; ++i)
            h = sign_mix11(h, part[i]);
    }
    for (; size >= sizeof(w); bytes += sizeof(w), size -= sizeof(w)) {
        memcpy(&w, bytes, sizeof(w));
        h = sign_mix11(h, w);
    }
    w = 0;
    memcpy(&w, bytes, size);
    return sign_mix11(h, w);
}

// The entry for these indices, which may still hold others.
static IndexRange *index_range(Gpu *g, const GeometryBuffer *b, uint32_t start, uint32_t count, uint32_t width) {
    // Meshes in one buffer start at round places, which only the high bits tell apart.
    uint32_t key = ((uint32_t)b->version * 2654435761u ^ start ^ (count * 31u) ^ width) * 2654435761u;
    _Static_assert(INDEX_RANGES == 1 << 12, "the key has 12 bits");
    return &g->geometry->ranges[key >> 20];
}

// `known` is zero when only the GPU has seen the index values.
static int index_bounds(Gpu *g, const Index *index, uint32_t first, uint32_t count, uint32_t *lowest,
                        uint32_t *last, int *known, int *moved) {
    GeometryBuffer *b = input_buffer(g, index->id, STREAMS, index->offset);
    uint32_t width = index->format == 57 ? 2 : index->format == 42 ? 4 : 0;
    // The CPU cannot check index values that a shader produced.
    if (!b || !b->initialized || b->shader_written || !(b->bind & 2) || !width || index->offset % width ||
        index->offset >= held_bytes(b) || (uint64_t)first + count > (held_bytes(b) - index->offset) / width)
        return INDEX_RANGE_ERROR;
    uint32_t start = index->offset + first * width;
    CHECK(read_mirror11(g, b, start, (uint64_t)start + count * width, moved));
    IndexRange *r = index_range(g, b, start, count, width);
    if (index->id == UINT32_MAX) {
        r = &g->geometry->local_indices;
        if (r->start != start || r->count != count || r->width != width)
            return INDEX_RANGE_ERROR;
        if (r->min > r->max) {
            // Robust access keeps every fetch inside the vertex buffers.
            *lowest = *last = *known = 0;
            return g->robust_access ? VK_SUCCESS : INDEX_RANGE_ERROR;
        }
    } else if (r->version != b->version || r->start != start || r->count != count || r->width != width) {
        const uint8_t *data =
            (b->mirror ? b->mirror->shadow : (const uint8_t *)b->page->storage.mapped) + start;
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
        *r = (IndexRange){b->version, start, count, width, lo, hi, sign_bytes11(count, data, (size_t)count * width)};
    }
    // fullDrawIndexUint32 is not enabled on the device.
    if (r->max > 0xffffff || (int64_t)r->min + index->base < 0)
        return INDEX_VALUE_ERROR;
    if (index->id != UINT32_MAX && start + count * width > b->page->read_end)
        b->page->read_end = start + count * width;
    *lowest = (uint32_t)((int64_t)r->min + index->base);
    *last = (uint32_t)((int64_t)r->max + index->base);
    return VK_SUCCESS;
}

// The last vertex view that stopped a Direct3D 12 draw of this thread.
static _Thread_local const char *vertex_reason12;
static void vertex_note12(const Gpu *g, const char *reason, unsigned slot, const Stream *s, uint32_t stride,
                          uint32_t width, uint64_t reads, uint32_t limit);

__attribute__((cold, noinline))
static int refused_view12(Gpu *g, const GeometryBuffer *b, unsigned slot, const Stream *s, uint32_t stride,
                          uint32_t width, uint64_t reads, uint32_t limit) {
    vertex_reason12 = !b ? "missing buffer" : !b->initialized ? "buffer without contents" :
                      !(b->bind & 1) ? "not a vertex buffer" :
                      s->stride != stride ? "stride differs from the pipeline" : "view past the buffer";
    vertex_note12(g, vertex_reason12, slot, s, stride, width, reads, limit);
    return VERTEX_RANGE_ERROR;
}

// Direct3D 12 reads zero past the end of a vertex view. The device does the same
// if it knows the size of the view, but drops the last element if it is not whole.
__attribute__((cold, noinline))
static uint32_t short_view12(Gpu *g, const Stream *s, unsigned slot, uint32_t width, uint32_t limit,
                             uint32_t capacity) {
    uint32_t end = limit < capacity ? limit : capacity;
    uint32_t bytes = end > s->offset ? end - s->offset : 0, rest = s->stride ? bytes % s->stride : 0;
    g->geometry->ends12[slot] = rest >= width && s->stride - rest <= capacity - end ? end + s->stride - rest : end;
    return end;
}

// Without strides the pipeline takes those of the views.
static int check_geometry(Gpu *g, const Stream streams[STREAMS], const uint32_t *strides,
                          const uint32_t *widths, uint32_t slots, uint32_t first, uint32_t count,
                          const Index *index, const uint32_t *limits, const uint32_t *rates,
                          uint32_t instance_start, uint32_t instances, int *moved) {
    if (!g->geometry || !streams || !count)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t lowest = first, last, past = 0;
    int known = 1;
    if (index) {
        CHECK(index_bounds(g, index, first, count, &lowest, &last, &known, moved));
    } else {
        if (count - 1 > UINT32_MAX - first)
            return VK_ERROR_INITIALIZATION_FAILED;
        last = first + count - 1;
    }
    for (uint32_t mask = slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        const Stream *s = &streams[i];
        if (!s->id && g->null12)
            continue;
        GeometryBuffer *b = input_buffer(g, s->id, i, s->offset);
        uint32_t start = rates[i] ? instance_start : lowest, element = last;
        if (rates[i])
            element = instance_start + (rates[i] == 1 ? instances - 1 : (instances - 1) / rates[i]);
        uint64_t end = (uint64_t)s->offset + (uint64_t)element * s->stride + widths[i];
        if (!known && !rates[i])
            end = s->offset;
        const uint32_t stride = strides ? strides[i] : s->stride;
        if (!b || !b->initialized || !(b->bind & 1) || s->stride != stride)
            return limits ? refused_view12(g, b, i, s, stride, widths[i], end, limits[i]) : VERTEX_RANGE_ERROR;
        if (end > held_bytes(b) || (limits && end > limits[i])) {
            // Direct3D 11 gives no limits, and its buffers still have to hold every read.
            if (!limits)
                return VERTEX_RANGE_ERROR;
            past |= 1u << i;
            g->geometry->reads12[i] = end;
            vertex_note12(g, "reads past the view", i, s, stride, widths[i], end, limits[i]);
            end = short_view12(g, s, i, widths[i], limits[i], held_bytes(b));
        }
        CHECK(read_mirror11(g, b, (uint64_t)s->offset + (uint64_t)start * s->stride, end, moved));
        if (s->id != UINT32_MAX && end > b->page->read_end)
            b->page->read_end = (uint32_t)end;
    }
    g->geometry->short12 = past;
    return VK_SUCCESS;
}

static int geometry_bounds(Gpu *g, const Stream streams[STREAMS], const uint32_t *strides,
                           const uint32_t *widths, uint32_t slots, uint32_t first, uint32_t count,
                           const Index *index, const uint32_t *limits, const uint32_t *rates,
                           uint32_t instance_start, uint32_t instances) {
    // Nothing in flight reads a new page, so a buffer can only move once.
    for (int moved = 1; moved;) {
        moved = 0;
        CHECK(check_geometry(g, streams, strides, widths, slots, first, count, index, limits, rates,
                             instance_start, instances, &moved));
    }
    return VK_SUCCESS;
}

// The place a draw reads from. Its page stays as it is while the batch is in flight.
static Bound stream_bound(Gpu *g, const Stream *streams, unsigned slot, uint32_t element) {
    const Stream *s = &streams[slot];
    Page *page = input_buffer(g, s->id, slot, s->offset)->page;
    page->used = g->batch;
    return (Bound){page->storage.buffer, page->offset + s->offset + element * s->stride};
}

static Bound index_bound(Gpu *g, const Index *index) {
    Page *page = input_buffer(g, index->id, STREAMS, index->offset)->page;
    page->used = g->batch;
    return (Bound){page->storage.buffer, page->offset + index->offset};
}

static int exact_views12(const Gpu *g) { return g->bounded12 && g->tiles.vertices; }

__attribute__((cold, noinline))
static void bind_short12(Gpu *g, Recorder *r, const Stream *streams, unsigned slot, uint32_t element) {
    const Stream *s = &streams[slot];
    Page *page = input_buffer(g, s->id, slot, s->offset)->page;
    const uint64_t start = s->offset + (uint64_t)element * s->stride, end = g->geometry->ends12[slot];
    if (start >= end) {
        use_stream(g, r, slot, (Bound){VK_NULL_HANDLE, UINT32_MAX}, 0);
        return;
    }
    page->used = g->batch;
    VkDeviceSize offset = page->offset + start, size = end - start, stride = s->stride;
    g->tiles.vertices(r->cmd, slot, 1, &page->storage.buffer, &offset, &size, r->loose ? &stride : NULL);
    // The next draw has to bind this slot again, without the size.
    r->vertices[slot] = (Bound){VK_NULL_HANDLE, UINT32_MAX - 1};
}

__attribute__((cold, noinline))
static int refused_copy12(Gpu *g, const Stream *streams, const char *reason) {
    const unsigned slot = __builtin_ctz(g->geometry->short12);
    vertex_reason12 = reason;
    vertex_note12(g, reason, slot, &streams[slot], streams[slot].stride, 0, g->geometry->reads12[slot],
                  g->geometry->ends12[slot]);
    return VERTEX_RANGE_ERROR;
}

// Other devices take a copy of the view with zeros after it.
__attribute__((cold, noinline))
static int pad_views12(Gpu *g, Stream *streams) {
    struct Geometry *geo = g->geometry;
    CHECK(begin(g));
    end_draw(g);
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 1, &barrier, 0, NULL, 0, NULL);
    for (uint32_t mask = geo->short12; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        Stream *s = &streams[i];
        Page *from = input_buffer(g, s->id, i, s->offset)->page, *to;
        const uint64_t size = geo->reads12[i] - s->offset;
        const uint32_t bytes = geo->ends12[i] > s->offset ? geo->ends12[i] - s->offset : 0;
        if (size > 64u << 20) {
            vertex_reason12 = "reads too far past the view";
            vertex_note12(g, vertex_reason12, i, s, s->stride, 0, geo->reads12[i], geo->ends12[i]);
            return VERTEX_RANGE_ERROR;
        }
        CHECK(geometry_page(g, size, GEOMETRY_LIMIT12, &to));
        memset((uint8_t *)to->storage.mapped + bytes, 0, size - bytes);
        if (bytes) {
            VkBufferCopy copy = {from->offset + s->offset, to->offset, bytes};
            vkCmdCopyBuffer(g->cmd, from->storage.buffer, to->storage.buffer, 1, &copy);
        }
        from->used = to->used = g->batch;
        // The batch keeps the page, and nothing after it does.
        release_geometry_page(g, to);
        geo->local[i].begin = to->offset;
        geo->local[i].page.storage.buffer = to->storage.buffer;
        geo->local[i].buffer = (GeometryBuffer){
            .page = &geo->local[i].page, .size = to->offset + size, .bind = 1, .initialized = 1};
        s->id = UINT32_MAX;
        s->offset = to->offset;
    }
    barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier.dstAccessMask = VK_ACCESS_VERTEX_ATTRIBUTE_READ_BIT;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_VERTEX_INPUT_BIT,
                         0, 1, &barrier, 0, NULL, 0, NULL);
    geo->short12 = 0;
    return VK_SUCCESS;
}

static void bind_geometry(Gpu *g, Recorder *r, const float *viewport, const Stream streams[STREAMS],
                          uint32_t slots, const Index *index, uint32_t instance_slots,
                          uint32_t instance_start, uint32_t manual, const uint32_t *rates, uint32_t base) {
    use_viewport(r, viewport);
    for (uint32_t mask = slots; mask; mask &= mask - 1) {
        unsigned i = __builtin_ctz(mask);
        if (!streams[i].id && g->null12) {
            // An empty Direct3D 12 vertex view reads zero.
            use_stream(g, r, i, (Bound){VK_NULL_HANDLE, UINT32_MAX}, 0);
            continue;
        }
        uint32_t element = 0;
        if (instance_slots & (1u << i))
            element = instance_start + ((manual & (1u << i)) ? base / rates[i] : 0);
        if (g->geometry->short12 & (1u << i))
            bind_short12(g, r, streams, i, element);
        else
            use_stream(g, r, i, stream_bound(g, streams, i, element), manual & (1u << i) ? 0 : streams[i].stride);
    }
    if (index)
        use_indices(r, index_bound(g, index), index->format);
}
