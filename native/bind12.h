#pragma once

typedef struct {
    union { Surface12 *surface; const void *data; Heap12 *heap; };
    union { uint32_t format, bytes; };
    uint32_t sampler[13];
} Bound12;

_Static_assert(sizeof(Bound12) == 64, "D3D12 resource binding ABI");

// Read synchronously by the calling thread only on a failed graphics bind.
static _Thread_local const char *bind_reason12;
static _Thread_local uint32_t bind_slot12;

const char *black_gpu_bind_error12(uint32_t *slot) {
    *slot = bind_slot12;
    return bind_reason12;
}

__attribute__((cold, noinline))
static int reject12(uint32_t slot, const char *reason, int code) {
    bind_slot12 = slot;
    bind_reason12 = reason;
    return code;
}

// Handles in the free list, sampler buckets and surface slots store the ID plus one.
static int reserve_id12(Gpu *g, ResourceKey key, uint32_t *id, Resource **out) {
    struct Material *m = g->material;
    uint32_t next = 0;
    if (m->free12) {
        *id = m->free12 - 1;
        next = m->objects[*id].next12;
    } else {
        *id = m->count;
    }
    CHECK(resource(g, *id, key, key.kind == CONSTANT_BUFFER ? key.width : 0, out));
    m->free12 = next;
    return VK_SUCCESS;
}

static void free_id12(struct Material *m, uint32_t id) {
    m->objects[id] = (Resource){.next12 = m->free12};
    m->free12 = id + 1;
}

enum { PAGE_BYTES12 = 1 << 20, UNIFORM_PAGES12 = 192 };

typedef struct {
    uint32_t id, offset, bytes;
} Slice12;

// Copies of guest memory. D3D12 fixes what a command list reads when the list
// executes, so an address and a size name the same bytes until another list
// starts. Every list brings its own stamp. Memory of the translator changes
// between commands and has no stamp. A new batch reuses the pages, so it
// forgets every copy.
typedef struct {
    const void *data;
    uint64_t stamp;
    uint32_t bytes, id, offset;
} Source12;

enum { SOURCES12 = 256 };

static Source12 *source12(Source12 *list, const void *data, uint32_t bytes) {
    uint64_t hash = ((uintptr_t)data ^ (uint64_t)bytes << 40) * UINT64_C(0x9e3779b97f4a7c15);
    return &list[hash >> 56];
}

static int copied12(const Source12 *s, const void *data, uint32_t bytes, uint64_t stamp) {
    return stamp && s->stamp == stamp && s->data == data && s->bytes == bytes;
}

static uint64_t stamp12(const Bound12 *item) {
    return item->sampler[4] | (uint64_t)item->sampler[5] << 32;
}

enum { UNIFORM_SOURCES12 = 4096 };

struct Uniforms12 {
    uint64_t batch;
    uint32_t pages[UNIFORM_PAGES12], page, cursor;
    Slice12 previous[MAX_BINDINGS], recent[256];
    Heap12 *zero_blocks;
    int wide;
    Source12 sources[UNIFORM_SOURCES12];
};

static struct Uniforms12 *binding_cache12(struct Material *m) {
    if (!m->uniforms12)
        m->uniforms12 = calloc(1, sizeof(*m->uniforms12));
    return m->uniforms12;
}

static int buffer_page12(Gpu *g, uint32_t bytes, VkBufferUsageFlags usage, uint32_t *handle) {
    Resource *r;
    uint32_t id;
    ResourceKey key = {.kind = CONSTANT_BUFFER, .width = bytes,
                       .storage = usage == VK_BUFFER_USAGE_STORAGE_BUFFER_BIT};
    CHECK(reserve_id12(g, key, &id, &r));
    if (usage == VK_BUFFER_USAGE_STORAGE_BUFFER_BIT)
        usage |= VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT;
    int rc = host_buffer(g, &r->uniform, bytes, usage);
    if (rc != VK_SUCCESS) {
        destroy_resource(g, r);
        free_id12(g->material, id);
        return rc;
    }
    r->initialized = 1;
    *handle = id + 1;
    return VK_SUCCESS;
}

static int intern_uniform12(Gpu *g, uint32_t slot, const void *data, uint32_t bytes,
                            uint32_t *id, uint32_t *offset) {
    struct Material *m = g->material;
    struct Uniforms12 *u = m->uniforms12;
    if (!data || !bytes || bytes > 65536)
        return VK_ERROR_INITIALIZATION_FAILED;
    const uint8_t *src = data;
    Slice12 prev = u->previous[slot];
    if (prev.bytes == bytes &&
        !memcmp((uint8_t *)m->objects[prev.id].uniform.mapped + prev.offset, src, bytes)) {
        *id = prev.id;
        *offset = prev.offset;
        return VK_SUCCESS;
    }
    uint64_t first = 0, last = 0;
    if (bytes >= 8) {
        memcpy(&first, src, 8);
        memcpy(&last, src + bytes - 8, 8);
    }
    uint64_t hash = (first ^ last ^ bytes) * UINT64_C(0x9e3779b97f4a7c15);
    Slice12 *hit = &u->recent[hash >> 56];
    if (hit->bytes == bytes && (hit->id != prev.id || hit->offset != prev.offset || !prev.bytes) &&
        !memcmp((uint8_t *)m->objects[hit->id].uniform.mapped + hit->offset, src, bytes)) {
        *id = hit->id;
        *offset = hit->offset;
        u->previous[slot] = *hit;
        return VK_SUCCESS;
    }
    size_t align = g->adapter->limits.minUniformBufferOffsetAlignment;
    size_t start = (u->cursor + align - 1) & ~(align - 1);
    // A resource can end inside the last vector. The rest of it reads as zero.
    const uint32_t rest = -bytes & 15;
    if (start + bytes + rest > PAGE_BYTES12) {
        if (u->page + 1 == UNIFORM_PAGES12) {
            fprintf(stderr, "compat vk12 uniform pages exhausted request=%u\n", bytes);
            return VK_ERROR_OUT_OF_DEVICE_MEMORY;
        }
        ++u->page;
        start = u->cursor = 0;
    }
    if (!u->pages[u->page])
        CHECK(buffer_page12(g, PAGE_BYTES12, VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT, &u->pages[u->page]));
    *id = u->pages[u->page] - 1;
    g->stats.frame.upload_bytes += bytes;
    memcpy((uint8_t *)m->objects[*id].uniform.mapped + start, src, bytes);
    if (rest)
        memset((uint8_t *)m->objects[*id].uniform.mapped + start + bytes, 0, rest);
    *offset = start;
    u->cursor = start + bytes + rest;
    *hit = u->previous[slot] = (Slice12){*id, *offset, bytes};
    return VK_SUCCESS;
}

static int uniform12(Gpu *g, uint32_t slot, const void *data, uint32_t bytes, uint64_t stamp,
                     uint32_t *id, uint32_t *offset) {
    struct Uniforms12 *u = binding_cache12(g->material);
    if (!u)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    // begin() excludes pending submissions. Earlier draws in this batch keep their slices.
    if (u->batch != g->batch) {
        u->batch = g->batch;
        u->cursor = u->page = 0;
        memset(u->previous, 0, sizeof(u->previous));
        memset(u->recent, 0, sizeof(u->recent));
        u->wide = 0;
        memset(u->sources, 0, SOURCES12 * sizeof(Source12));
    }
    Source12 *from;
    if (u->wide) {
        // CBVs start on 256-byte boundaries. Fold in the next twelve bits
        // so that views a page or a megabyte apart do not all collide.
        uintptr_t block = (uintptr_t)data >> 8;
        from = &u->sources[(block ^ (block >> 12)) & (UNIFORM_SOURCES12 - 1)];
    } else {
        from = source12(u->sources, data, bytes);
    }
    if (copied12(from, data, bytes, stamp)) {
        *id = from->id;
        *offset = from->offset;
        return VK_SUCCESS;
    }
    CHECK(intern_uniform12(g, slot, data, bytes, id, offset));
    if (stamp) {
        *from = (Source12){data, stamp, bytes, *id, *offset};
        // A resident heap can revisit thousands of views in a single list.
        // Clear the extra buckets only in batches large enough to use them.
        if (!u->wide && u->cursor >= (64 << 10)) {
            memset(u->sources + SOURCES12, 0, sizeof(u->sources) - SOURCES12 * sizeof(Source12));
            u->wide = 1;
        }
    }
    return VK_SUCCESS;
}

// A small view can evict a much larger copy from the address table. Keep
// the last large views in the batch as well. Their IDs name immutable slices
// until the batch ends, and the stamp still has to match the current list.
enum { LARGE_RAW12 = 32, LARGE_BYTES12 = 64 << 10 };

struct Raw12 {
    uint64_t batch;
    uint32_t pages[UNIFORM_PAGES12], cursor[UNIFORM_PAGES12];
    uint32_t previous[MAX_BINDINGS], recent[256];
    uint32_t views[MAX_RESOURCES], used;
    Source12 sources[SOURCES12];
    Source12 large[LARGE_RAW12];
    uint32_t next, count;
};

static int same_raw12(const struct Material *m, uint32_t handle, const void *data, uint32_t bytes) {
    if (!handle)
        return 0;
    const Resource *r = &m->objects[handle - 1];
    return r->raw.bytes == bytes &&
           !memcmp((uint8_t *)m->objects[r->source].uniform.mapped + r->raw.offset, data, bytes);
}

static int intern_raw12(Gpu *g, uint32_t slot, const void *data, uint32_t bytes, uint32_t *id) {
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    if (!data || !bytes || bytes > (64u << 20) || bytes > limits->maxStorageBufferRange)
        return VK_ERROR_INITIALIZATION_FAILED;
    struct Material *m = g->material;
    struct Raw12 *a = m->raw12;
    uint32_t prev = a->previous[slot];
    if (same_raw12(m, prev, data, bytes)) {
        *id = prev - 1;
        return VK_SUCCESS;
    }
    uint32_t first = 0, last = 0;
    uint32_t key_bytes = bytes < 4 ? bytes : 4;
    memcpy(&first, data, key_bytes);
    memcpy(&last, (const uint8_t *)data + bytes - key_bytes, key_bytes);
    uint32_t hash = (first + 31 * last + bytes) * 0x9e3779b9u;
    uint32_t *hit = &a->recent[hash >> 24];
    if (*hit != prev && same_raw12(m, *hit, data, bytes)) {
        a->previous[slot] = *hit;
        *id = *hit - 1;
        return VK_SUCCESS;
    }
    if (a->used == MAX_RESOURCES)
        return VK_ERROR_TOO_MANY_OBJECTS;
    size_t align = limits->minStorageBufferOffsetAlignment;
    if (align < limits->minTexelBufferOffsetAlignment)
        align = limits->minTexelBufferOffsetAlignment;
    for (unsigned i = 0; i < UNIFORM_PAGES12; ++i) {
        if (!a->pages[i]) {
            uint32_t size = PAGE_BYTES12;
            while (size < bytes)
                size *= 2;
            CHECK(buffer_page12(g, size, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT, &a->pages[i]));
        }
        uint32_t page = a->pages[i] - 1;
        size_t start = (a->cursor[i] + align - 1) & ~(align - 1);
        if (start + bytes > m->objects[page].uniform.size)
            continue;
        // A descriptor's range defines OpArrayLength. Never rewrite a view in flight.
        Resource *view;
        if (!a->views[a->used]) {
            CHECK(reserve_id12(g, (ResourceKey){.kind = RAW_ALIAS}, id, &view));
            a->views[a->used] = *id + 1;
        } else {
            *id = a->views[a->used] - 1;
            view = &m->objects[*id];
            if (view->source != page || view->raw.offset != start || view->raw.bytes != bytes)
                view->serial = ++m->serial;
        }
        view->source = page;
        view->raw.offset = start;
        view->raw.bytes = bytes;
        g->stats.frame.upload_bytes += bytes;
        memcpy((uint8_t *)m->objects[page].uniform.mapped + start, data, bytes);
        a->cursor[i] = start + bytes;
        ++a->used;
        *hit = a->previous[slot] = *id + 1;
        return VK_SUCCESS;
    }
    fprintf(stderr, "compat vk12 raw pages exhausted request=%u views=%u\n", bytes, a->used);
    return VK_ERROR_OUT_OF_DEVICE_MEMORY;
}

static int raw12(Gpu *g, uint32_t slot, const void *data, uint32_t bytes, uint64_t stamp, uint32_t *id) {
    struct Material *m = g->material;
    if (!m->raw12)
        m->raw12 = calloc(1, sizeof(*m->raw12));
    struct Raw12 *a = m->raw12;
    if (!a)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (a->batch != g->batch) {
        a->batch = g->batch;
        a->used = 0;
        a->next = a->count = 0;
        memset(a->cursor, 0, sizeof(a->cursor));
        memset(a->previous, 0, sizeof(a->previous));
        memset(a->recent, 0, sizeof(a->recent));
        memset(a->sources, 0, sizeof(a->sources));
    }
    Source12 *from = source12(a->sources, data, bytes);
    if (copied12(from, data, bytes, stamp)) {
        *id = from->id;
        return VK_SUCCESS;
    }
    if (stamp && bytes >= LARGE_BYTES12) {
        for (uint32_t i = 0; i < a->count; ++i) {
            if (copied12(&a->large[i], data, bytes, stamp)) {
                *from = a->large[i];
                *id = from->id;
                return VK_SUCCESS;
            }
        }
    }
    CHECK(intern_raw12(g, slot, data, bytes, id));
    if (stamp) {
        *from = (Source12){data, stamp, bytes, *id, 0};
        if (bytes >= LARGE_BYTES12) {
            a->large[a->next] = *from;
            a->next = (a->next + 1) % LARGE_RAW12;
            if (a->count < LARGE_RAW12)
                ++a->count;
        }
    }
    return VK_SUCCESS;
}

// Whether the open batch used half of a budget that a submission renews.
int black_gpu_pressure12(const Gpu *g) {
    const struct Material *m = g->material;
    const struct Uniforms12 *u = m ? m->uniforms12 : NULL;
    const struct Raw12 *a = m ? m->raw12 : NULL;
    return (u && u->batch == g->batch && u->page >= UNIFORM_PAGES12 / 2) ||
           (a && a->batch == g->batch && (a->used >= MAX_RESOURCES / 2 || a->cursor[UNIFORM_PAGES12 / 2]));
}

static int sampler_failure12(const uint32_t *d) {
    float border[4];
    memcpy(border, &d[7], sizeof(border));
    fprintf(stderr, "compat vk12 sampler filter=%x address=%u,%u,%u aniso=%u compare=%u border=%g,%g,%g,%g\n",
            d[0], d[1], d[2], d[3], d[5], d[6], border[0], border[1], border[2], border[3]);
    return VK_ERROR_FEATURE_NOT_PRESENT;
}

static int sampler12(Gpu *g, const uint32_t *d, uint32_t *id) {
    // Bits 7 and 8 select the reduction: average, comparison, minimum or maximum.
    uint32_t mode = d[0] & 0x180u, comparison = mode == 0x80u;
    uint32_t filter = d[0] & ~(comparison ? 0x80u : 0u);
    uint32_t aniso = filter & 0x40 ? d[5] : 1;
    uint32_t compare = comparison ? d[6] : 0;
    if (comparison && (!compare || compare > 8))
        return sampler_failure12(d);
    if ((filter & ~0x1d5u) || ((filter & 0x40) && (filter & 0x14) != 0x14) || !aniso ||
        ((mode & 0x100u) && !(g->sampler_ext12 & 1)))
        return sampler_failure12(d);
    if ((filter & 0x40) && aniso > g->adapter->max_anisotropy)
        return sampler_failure12(d);
    for (unsigned i = 1; i < 4; ++i)
        if (!d[i] || d[i] > (g->sampler_ext12 & 2 ? 5u : 4u))
            return sampler_failure12(d);
    VkBorderColor border = VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK;
    if (d[1] == 4 || d[2] == 4 || d[3] == 4) {
        float rgba[4];
        memcpy(rgba, &d[7], sizeof(rgba));
        if (rgba[0] != rgba[1] || rgba[0] != rgba[2])
            return sampler_failure12(d);
        if (rgba[0] == 0 && rgba[3] == 1)
            border = VK_BORDER_COLOR_FLOAT_OPAQUE_BLACK;
        else if (rgba[0] == 1 && rgba[3] == 1)
            border = VK_BORDER_COLOR_FLOAT_OPAQUE_WHITE;
        else if (rgba[0] != 0 || rgba[3] != 0)
            return sampler_failure12(d);
    }
    ResourceKey key = {.kind = SAMPLER_STATE, .filter = filter, .anisotropy = aniso,
                       .address = d[1] | (d[2] << 4) | (d[3] << 8) | (border << 12) | (compare << 16)};
    memcpy(&key.bias, &d[4], sizeof(float));
    memcpy(&key.min, &d[11], sizeof(float));
    memcpy(&key.max, &d[12], sizeof(float));
    if (!isfinite(key.bias) || !isfinite(key.min) || !isfinite(key.max) || key.min > key.max)
        return VK_ERROR_INITIALIZATION_FAILED;
    struct Material *m = g->material;
    uint32_t hash = key.address ^ filter ^ (aniso << 16) ^ d[4] ^ d[11] ^ d[12];
    uint32_t *bucket = &m->samplers12[(hash * 0x9e3779b9u) >> 25];
    for (uint32_t h = *bucket; h; h = m->objects[h - 1].next12) {
        if (!memcmp(&m->objects[h - 1].key, &key, sizeof(key))) {
            *id = h - 1;
            return VK_SUCCESS;
        }
    }
    if (m->sampler_count12 >= 4096 || m->sampler_count12 >= g->adapter->limits.maxSamplerAllocationCount) {
        static int reported;
        if (!reported++)
            fprintf(stderr, "compat vk12 sampler limit=%u count=%u filter=%x address=%u,%u,%u bias=%x min=%x max=%x aniso=%u\n",
                    g->adapter->limits.maxSamplerAllocationCount, m->sampler_count12, d[0], d[1], d[2], d[3],
                    d[4], d[11], d[12], d[5]);
        return VK_ERROR_TOO_MANY_OBJECTS;
    }
    Resource *r;
    int rc = reserve_id12(g, key, id, &r), made = rc == VK_SUCCESS;
    if (made)
        rc = make_sampler(g, r, border);
    if (rc != VK_SUCCESS) {
        fprintf(stderr, "compat vk12 sampler rc=%d made=%d count=%u objects=%u limit=%u filter=%x address=%x bias=%g "
                "min=%g max=%g aniso=%u\n", rc, made, m->sampler_count12, m->count,
                g->adapter->limits.maxSamplerAllocationCount, filter, key.address, key.bias, key.min, key.max, aniso);
        if (made)
            free_id12(m, *id);
        return rc;
    }
    r->next12 = *bucket;
    *bucket = *id + 1;
    ++m->sampler_count12;
    return VK_SUCCESS;
}

// Committed textures use default heap flags. Defer zero initialization until
// the first read of each level so a preceding upload or clear needs no extra commands.
static int initialize_mips12(Gpu *g, Surface12 *s, uint32_t missing, uint32_t layer) {
    if (depth_image12(s)) {
        if (!depth_parts12(s) && (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)) {
            if (pending_clear(g, &s->target)) {
                flush_tile_target(g, &s->target);
                return VK_SUCCESS;
            }
            return black_surface_clear_depth12(g, s, 0.0f);
        }
        // The first use defines both planes. Later transfers touch only their
        // own plane, so the shared layout also tells when both have contents.
        const VkImageLayout dst = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        const VkClearDepthStencilValue zero = {0};
        VkImageSubresourceRange range = dsv_range12(s);
        range.baseArrayLayer = layer;
        for (; missing; missing &= missing - 1) {
            range.baseMipLevel = __builtin_ctz(missing);
            if (!undefined_part12(s, range.baseMipLevel, layer))
                continue;
            CHECK(prepare_transfer12(g, s, layer, range.baseMipLevel, dst, 0));
            vkCmdClearDepthStencilImage(g->cmd, s->target.image, dst, &zero, 1, &range);
        }
        return VK_SUCCESS;
    }
    if (s->bc) {
        for (uint32_t bits = missing; bits; bits &= bits - 1) {
            uint32_t sub = layer * s->target.levels + __builtin_ctz(bits);
            CHECK(upload_bc12(g, s, sub, (VkOffset3D){0}, bc_extent12(s, sub), NULL, 0, 0));
        }
        return VK_SUCCESS;
    }
    TexelBlock block = surface_block12(s->format12);
    Heap12 *zero = NULL;
    if (block.dim != 1) {
        // Vulkan cannot clear BC images. A zero-filled GPU buffer covers a
        // 4096 x 256 stripe even at 16 bytes per 4 x 4 block.
        if (block.dim != 4 || block.bytes > 16 || s->extent.width > 4096 || s->extent.height > 4096)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        CHECK(material(g));
        struct Uniforms12 *u = binding_cache12(g->material);
        if (!u)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        if (!u->zero_blocks)
            CHECK(black_heap_create12(g, DEFAULT12, 1 << 20, 1, &u->zero_blocks));
        zero = u->zero_blocks;
    }
    CHECK(prepare_transfer12(g, s, layer, __builtin_ctz(missing), VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1));
    s->batch = g->batch;
    uint32_t count = 0;
    if (zero) {
        access12(g, zero, VK_ACCESS_TRANSFER_READ_BIT);
        // Each height halves. At most 16 + 8 + 4 + 2 stripes, then one per level.
        VkBufferImageCopy stripes[30 + MAX_MIPS12];
        for (uint32_t bits = missing; bits; bits &= bits - 1) {
            uint32_t level = __builtin_ctz(bits);
            uint32_t width = mip_size(s->extent.width, level);
            uint32_t height = mip_size(s->extent.height, level);
            uint32_t step = zero->storage.size / (blocks(width, 4) * block.bytes) * 4;
            for (uint32_t y = 0; y < height; y += step) {
                uint32_t left = height - y;
                stripes[count++] = (VkBufferImageCopy){
                    .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, level, layer + s->target.slice, 1},
                    .imageOffset = {0, (int32_t)y, 0},
                    .imageExtent = {width, left < step ? left : step, 1}};
            }
        }
        vkCmdCopyBufferToImage(g->cmd, zero->storage.buffer, s->target.image,
                               VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, count, stripes);
    } else {
        VkClearColorValue color = {0};
        VkImageSubresourceRange ranges[MAX_MIPS12];
        for (uint32_t bits = missing; bits; bits &= bits - 1)
            ranges[count++] = (VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT,
                                                       __builtin_ctz(bits), 1, layer + s->target.slice, 1};
        vkCmdClearColorImage(g->cmd, s->target.image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                             &color, count, ranges);
    }
    s->missing_mips &= ~missing;
    return VK_SUCCESS;
}

// One draw can read an image through several mappings, so each keeps its own identifier.
static int mapped_id12(Gpu *g, Surface12 *s, uint32_t format, uint32_t mapping, uint32_t layers, uint32_t *id) {
    uint32_t key = mapping | (format << 16);
    for (unsigned i = 0; i < 4; ++i) {
        if (s->views.mapped_srv[i] && s->views.mapped_key[i] == key) {
            *id = s->views.mapped_srv[i] - 1;
            return VK_SUCCESS;
        }
    }
    VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, 0, s->target.levels, 0, 1};
    VkImageView view;
    CHECK(mapped_view12(g, s, format, default_view12(s), range, VK_IMAGE_USAGE_SAMPLED_BIT, mapping, 0, &view));
    unsigned at = s->views.mapped_next++ % 4;
    Resource *r;
    if (s->views.mapped_srv[at]) {
        *id = s->views.mapped_srv[at] - 1;
        r = &g->material->objects[*id];
        r->serial = ++g->material->serial;
    } else {
        CHECK(reserve_id12(g, (ResourceKey){.kind = MIP_ALIAS, .storage = !!(s->usage & VK_IMAGE_USAGE_STORAGE_BIT)},
                           id, &r));
        s->views.mapped_srv[at] = *id + 1;
    }
    r->image = s->target.image;
    r->format = s->format;
    r->view = view;
    r->source = *id;
    r->range = (ViewRange){(1u << s->target.levels) - 1, 0, 1, layers};
    r->initialized = r->range.mask;
    s->views.mapped_key[at] = key;
    return VK_SUCCESS;
}

static int surface_id12(Gpu *g, Surface12 *s, uint32_t format, int storage, uint32_t mapping,
                        uint32_t layers, uint32_t slot, uint32_t *id) {
    if (!s)
        return reject12(slot, "missing image", VK_ERROR_INITIALIZATION_FAILED);
    if (s->layers > 1)
        return reject12(slot, "array sampling unsupported", VK_ERROR_FORMAT_NOT_SUPPORTED);
    if (layers != (s->type == VK_IMAGE_TYPE_3D ? UINT32_MAX - 1 : 1) &&
        !(layers == UINT32_MAX - 2 && !storage && s->type == VK_IMAGE_TYPE_2D && s->extent.height == 1))
        return reject12(slot, "image dimension mismatch", VK_ERROR_FORMAT_NOT_SUPPORTED);
    if (selected_color12(g, s))
        return reject12(slot, "image is color output", VK_ERROR_INITIALIZATION_FAILED);
    if (s == g->draw_depth12 && !g->depth_read12)
        return reject12(slot, "image is writable depth output", VK_ERROR_INITIALIZATION_FAILED);
    if (storage) {
        if (!(s->usage & VK_IMAGE_USAGE_STORAGE_BIT) ||
            (format != 28 && !(((format == 41 && s->format == VK_FORMAT_R32_SFLOAT) ||
                                (format == 16 && s->format == VK_FORMAT_R32G32_SFLOAT)) &&
                               s->type == VK_IMAGE_TYPE_2D && s->samples == VK_SAMPLE_COUNT_1_BIT)))
            return reject12(slot, "image lacks UAV support", VK_ERROR_FORMAT_NOT_SUPPORTED);
    } else if (!(s->usage & VK_IMAGE_USAGE_SAMPLED_BIT)) {
        return reject12(slot, "image lacks sampled usage", VK_ERROR_INITIALIZATION_FAILED);
    }
    if (!compatible_view12(s->format12, format))
        return reject12(slot, "incompatible view format", VK_ERROR_FORMAT_NOT_SUPPORTED);
    unsigned alternate = format != surface_formats12[s->format12].primary;
    if (mapping) {
        int rc = mapped_id12(g, s, format, mapping, layers, id);
        if (rc)
            return reject12(slot, "map image components", rc);
    } else if (!s->views.srv[alternate]) {
        VkImageView view = alternate ? s->views.alternate : s->target.view;
        if (!view)
            return reject12(slot, alternate ? "missing alternate view" : "missing primary view",
                            VK_ERROR_INITIALIZATION_FAILED);
        Resource *r;
        ResourceKey key = {.kind = MIP_ALIAS, .storage = !!(s->usage & VK_IMAGE_USAGE_STORAGE_BIT)};
        int rc = reserve_id12(g, key, id, &r);
        if (rc)
            return reject12(slot, "allocate image alias", rc);
        r->image = s->target.image;
        r->format = s->format;
        r->view = view;
        r->source = *id;
        r->range = (ViewRange){(1u << s->target.levels) - 1, 0, 1, layers};
        r->initialized = r->range.mask;
        s->views.srv[alternate] = *id + 1;
    } else {
        *id = s->views.srv[alternate] - 1;
    }
    if (!storage && (s->missing_mips || s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)) {
        int rc = initialize_mips12(g, s, s->missing_mips ? s->missing_mips : 1, 0);
        if (rc)
            return reject12(slot, "initialize committed image", rc);
    }
    return VK_SUCCESS;
}

__attribute__((cold, noinline))
static int rejected_set12(Gpu *g, DescriptorLayout *layout, const uint32_t *ids, int rc) {
    struct Material *m = g->material;
    if (!layout->layout)
        return reject12(UINT32_MAX, "missing descriptor set layout", rc);
    for (uint32_t i = 0; i < layout->slots; ++i) {
        if (ids[i] >= m->count || !m->objects[ids[i]].serial)
            return reject12(i, "expired descriptor", rc);
        const Resource *r = &m->objects[ids[i]];
        VkDescriptorType type = layout->bindings[i].descriptorType;
        if (type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && !texture_view_ready(m, r, layout->layers[i]))
            return reject12(i, "sampled view not ready", rc);
        if (type == VK_DESCRIPTOR_TYPE_SAMPLER && !r->sampler)
            return reject12(i, "missing sampler", rc);
        if (type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER && !raw_view_ready(m, r))
            return reject12(i, "raw view not ready", rc);
        if (type == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC &&
            (r->key.kind != CONSTANT_BUFFER || !r->initialized || !r->uniform.buffer ||
             !layout->vectors[i] || layout->vectors[i] * 16 > r->uniform.size))
            return reject12(i, "uniform range not ready", rc);
        if (type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && r->format == VK_FORMAT_D32_SFLOAT &&
            rc == VK_ERROR_FEATURE_NOT_PRESENT && !g->adapter->depth_linear12)
            return reject12(i, "depth filtering unsupported", rc);
    }
    return reject12(UINT32_MAX, "allocate descriptor set", rc);
}

static int descriptors12(Gpu *g, DescriptorLayout *layout, const Bound12 *items,
                         uint32_t *offsets, const VkDescriptorBufferInfo *linear, Descriptors **out) {
    uint32_t ids[MAX_BINDINGS], count = layout->slots;
    for (uint32_t i = 0; i < count; ++i) {
        VkDescriptorType ty = layout->bindings[i].descriptorType;
        if (ty == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE) {
            CHECK(surface_id12(g, items[i].surface, items[i].format, 0, items[i].sampler[0], layout->layers[i], i, &ids[i]));
        } else if (ty == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE) {
            CHECK(surface_id12(g, items[i].surface, items[i].format, 1, 0, layout->layers[i], i, &ids[i]));
        } else if (ty == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER) {
            if (linear && layout->bindings[i].binding == 160)
                continue;
            int rc = raw12(g, i, items[i].data, items[i].bytes, 0, &ids[i]);
            if (rc)
                return reject12(i, "upload raw buffer", rc);
        } else if (ty == VK_DESCRIPTOR_TYPE_SAMPLER && !items[i].surface) {
            int rc = sampler12(g, items[i].sampler, &ids[i]);
            if (rc)
                return reject12(i, "sampler state", rc);
        } else if (ty == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC) {
            if (items[i].bytes != 16 * layout->vectors[i])
                return reject12(i, "uniform size mismatch", VK_ERROR_INITIALIZATION_FAILED);
            int rc = uniform12(g, i, items[i].data, items[i].bytes, 0, &ids[i],
                               &offsets[layout->dynamic_index[i]]);
            if (rc)
                return reject12(i, "upload uniform", rc);
        } else {
            return reject12(i, "descriptor type or layers", VK_ERROR_FEATURE_NOT_PRESENT);
        }
    }
    int rc = write_set(g, layout, ids, count, linear, out);
    return rc && layout->kind == DRAW12 ? rejected_set12(g, layout, ids, rc) : rc;
}

static void sample_depth12(Gpu *g, Surface12 *s) {
    if (s->target.layout != VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL) {
        end_draw(g);
        VkImageSubresourceRange range = depth_range12;
        range.baseArrayLayer = s->target.slice;
        transition_depth12(g, &s->target, range,
                         VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL);
    }
}

int black_gpu_bind12(Gpu *g, const Bound12 *items, uint32_t count) {
    struct Material *m = g->material;
    if (!m || !m->active)
        return reject12(UINT32_MAX, "missing active layout", VK_ERROR_INITIALIZATION_FAILED);
    if (!items || !count || count != m->active->slots)
        return reject12(UINT32_MAX, "descriptor count mismatch", VK_ERROR_INITIALIZATION_FAILED);
    if (m->active->kind != DRAW12)
        return reject12(UINT32_MAX, "layout is not DRAW12", VK_ERROR_INITIALIZATION_FAILED);
    uint32_t offsets[MAX_BINDINGS];
    DescriptorLayout *layout = m->active;
    int rc = begin(g);
    if (rc)
        return reject12(UINT32_MAX, "begin command buffer", rc);
    Descriptors *entry;
    CHECK(descriptors12(g, layout, items, offsets, NULL, &entry));
    for (uint32_t i = 0; i < count; ++i) {
        if (layout->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE)
            continue;
        Surface12 *s = items[i].surface;
        if (s->format == VK_FORMAT_D32_SFLOAT)
            sample_depth12(g, s);
        else if (s->target.layout != VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL) {
            rc = prepare_image(g, &s->target, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL);
            if (rc)
                return reject12(i, "transition sampled image", rc);
        }
        mark_read12(g, s);
    }
    size_t bytes = layout->dynamic_count * sizeof(*offsets);
    if (bytes && memcmp(m->offsets12, offsets, bytes)) {
        memcpy(m->offsets12, offsets, bytes);
        m->dirty = 1;
    }
    m->dirty |= m->bound != entry;
    m->bound = entry;
    return VK_SUCCESS;
}
