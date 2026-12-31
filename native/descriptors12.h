#pragma once

typedef struct {
    uint32_t binding, element;
    Bound12 item;
} Write12;

// Cache resolved Vulkan handles, not guest pointers. Uploads can be modified
// between calls. Resource barriers and upload interning run even on hits.
typedef struct {
    uint32_t binding, element, format;
    union {
        VkDescriptorImageInfo image;
        VkDescriptorBufferInfo buffer;
    };
} DescriptorKey12;

typedef struct DescriptorBatch12 DescriptorBatch12;

typedef struct {
    VkDescriptorSet set;
    DescriptorBatch12 *pool;
    uint64_t batch, views, resets;
    uint32_t count, hash;
    DescriptorKey12 *keys;
} SetEntry12;

// Eight entries share each hash prefix. The table doubles when a set still in
// use would be evicted.
enum { SET_WAYS12 = 8, MIN_SETS12 = 16, MAX_SETS12 = 1024, MAX_SET_POOLS12 = 64 };

enum { SETS_PER_POOL12 = 32, FIRST_SETS12 = 4 };

typedef struct SetCache12 {
    SetEntry12 *entries, *last;
    DescriptorKey12 *scratch;
    // Lasting sets fill one pool at a time, even across submissions.
    DescriptorBatch12 *open, *unscanned;
    uint64_t scan_batch;
    unsigned scan_held;
    uint32_t capacity, size, pools;
    // Moves of each constant buffer, in binding order. They are not part of the key.
    uint32_t offsets[MAX_DYNAMIC12];
} SetCache12;

// Descriptor sets and buffer views stay immutable until their pool is reset.
// Do not recycle pools referenced by the previous frame in flight.
struct DescriptorBatch12 {
    struct DescriptorBatch12 *next;
    uint64_t batch, resets;
    VkDescriptorPool pool;
    uint32_t used, capacity, filled, views, allocated;
    VkBufferView *texels;
    // The first filled handles survive recycling. Only sets without arrays
    // can do this since every write replaces all of their descriptors.
    VkDescriptorSet *sets;
};

static void reset_views12(Gpu *g, DescriptorBatch12 *b) {
    while (b->views)
        vkDestroyBufferView(g->device, b->texels[--b->views], NULL);
}

static void free_sets12(Gpu *g, Sets12 *s) {
    SetCache12 *cache = s->cache;
    if (cache) {
        for (unsigned i = 0; i < cache->size; ++i)
            free(cache->entries[i].keys);
        free(cache->entries);
        free(cache->scratch);
        free(cache);
    }
    while (s->batches) {
        DescriptorBatch12 *b = s->batches;
        s->batches = b->next;
        vkDestroyDescriptorPool(g->device, b->pool, NULL);
        reset_views12(g, b);
        free(b->texels);
        free(b->sets);
        free(b);
    }
}

// The arrays of a pipeline are its own: it goes on using what it wrote there until
// it writes them again, and another pipeline cannot know that.
static Sets12 *sets12(Pipeline12 *p, unsigned index) {
    return index ? &p->indexed : &p->layout->fixed;
}

// Sets with fixed descriptors outlive a submission. The indexed set is large,
// is written for each batch and keeps its own retained handle.
static int lasting_set12(const Pipeline12 *p, unsigned index) {
    return !index && p->gpu->lasting_sets12;
}

static int fill_pool12(Pipeline12 *p, unsigned index, DescriptorBatch12 *b, uint32_t end) {
    VkDescriptorSetLayout layouts[SETS_PER_POOL12];
    uint32_t count = end - b->filled;
    for (uint32_t i = 0; i < count; ++i)
        layouts[i] = p->layout->sets[index];
    const VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .descriptorPool = b->pool, .descriptorSetCount = count, .pSetLayouts = layouts};
    CHECK(vkAllocateDescriptorSets(p->gpu->device, &alloc, b->sets + b->filled));
    b->filled = end;
    return VK_SUCCESS;
}

static int next_set12(Pipeline12 *p, unsigned index, DescriptorBatch12 **out, VkDescriptorSet *set) {
    Gpu *g = p->gpu;
    const Layout12 *l = p->layout;
    Sets12 *own = sets12(p, index);
    SetCache12 *c = own->cache;
    int lasting = lasting_set12(p, index);
    DescriptorBatch12 *b = lasting ? c->open : NULL, *next = NULL;
    if (!b) {
        // A skipped pool stays busy until the batch ends or a fence retires.
        // Cache only the start of the search, never permission to recycle.
        b = lasting && c->scan_batch == g->batch && c->scan_held == g->held12
            ? c->unscanned : own->batches;
        while (b && (is_held12(g, b->batch) ||
                     (b->batch == g->batch && (lasting || b->used == b->capacity))))
            b = b->next;
        if (b)
            next = b->next;
    }
    if (!b) {
        uint32_t counts[9] = {0}, n = 0;
        int indexed = 0, arrays = 0;
        for (uint32_t i = 0; i < l->count; ++i) {
            const Slot12 *s = &l->slots[i];
            if (set_index12(s) != index)
                continue;
            indexed |= s->count == UINT32_MAX;
            arrays |= l->capacity[i] != 1;
            counts[layout_type12(l, i)] += l->capacity[i];
        }
        uint32_t capacity = indexed ? 1 : SETS_PER_POOL12;
        VkDescriptorPoolSize sizes[9];
        for (uint32_t i = 0; i < 9; ++i)
            if (counts[i])
                sizes[n++] = (VkDescriptorPoolSize){i, counts[i] * capacity};
        VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
            .maxSets = capacity, .poolSizeCount = n, .pPoolSizes = sizes,
            .flags = indexed ? VK_DESCRIPTOR_POOL_CREATE_UPDATE_AFTER_BIND_BIT : 0};
        b = calloc(1, sizeof(*b));
        if (!b)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        b->capacity = capacity;
        const int64_t held = ledger_pooled();
        int rc = vkCreateDescriptorPool(g->device, &pool, NULL, &b->pool);
        if (!rc && !arrays && g->pool_sets12) {
            // Most layouts use only a few sets. Keep the full pool capacity
            // but defer the rest of the first allocation until the fifth miss.
            uint32_t first = !own->batches && capacity > FIRST_SETS12 ? FIRST_SETS12 : capacity;
            b->sets = malloc(capacity * sizeof(*b->sets));
            rc = b->sets ? fill_pool12(p, index, b, first) : VK_ERROR_OUT_OF_HOST_MEMORY;
        }
        if (rc) {
            vkDestroyDescriptorPool(g->device, b->pool, NULL);
            free(b->sets);
            free(b);
            return rc;
        }
        ledger_pool(indexed ? LEDGER_INDEXED : LEDGER_FIXED, held);
        b->next = own->batches;
        own->batches = b;
        ++c->pools;
    } else if ((!lasting || !c->open) && b->batch != g->batch) {
        if (!b->sets)
            CHECK(vkResetDescriptorPool(g->device, b->pool, 0));
        reset_views12(g, b);
        b->used = 0;
        ++b->resets;
    }
    if (lasting && !c->open) {
        c->open = b;
        c->scan_batch = g->batch;
        c->scan_held = g->held12;
        c->unscanned = next;
    }
    if (b->sets) {
        if (b->used == b->filled)
            CHECK(fill_pool12(p, index, b, b->capacity));
        *set = b->sets[b->used];
    } else {
        VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
            .descriptorPool = b->pool, .descriptorSetCount = 1, .pSetLayouts = &l->sets[index]};
        CHECK(vkAllocateDescriptorSets(g->device, &alloc, set));
    }
    b->batch = g->batch;
    ++b->used;
    if (lasting && b->used == b->capacity)
        c->open = NULL;
    *out = b;
    return VK_SUCCESS;
}

static int buffer_descriptor12(Gpu *g, const Slot12 *s,
                               const Bound12 *v, VkDescriptorBufferInfo *buffer) {
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    int uniform = s->type == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;
    int typed = s->type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER ||
                s->type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;
    uint32_t bytes = v->bytes;
    if (g->null12 && !v->data) {
        *buffer = (VkDescriptorBufferInfo){.range = VK_WHOLE_SIZE};
        return VK_SUCCESS;
    }
    if (!bytes || !v->data || bytes > (uniform ? limits->maxUniformBufferRange : limits->maxStorageBufferRange))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (v->sampler[3]) {
        Heap12 *heap = v->heap;
        uint64_t offset = v->sampler[0] | ((uint64_t)v->sampler[1] << 32);
        uint64_t align = typed ? limits->minTexelBufferOffsetAlignment :
                         uniform ? limits->minUniformBufferOffsetAlignment : limits->minStorageBufferOffsetAlignment;
        if (heap->retired || (heap->kind != DEFAULT12 && !placed_upload12(heap)) || offset % align ||
            offset > heap->storage.size || bytes > heap->storage.size - offset)
            return VK_ERROR_INITIALIZATION_FAILED;
        if (!g->ahead12)
            shader_access12(g, heap, uniform ? VK_ACCESS_UNIFORM_READ_BIT :
                     s->kind == 0 ? VK_ACCESS_SHADER_READ_BIT : UAV_ACCESS12);
        *buffer = (VkDescriptorBufferInfo){heap->storage.buffer, offset, bytes};
    } else {
        uint32_t id, offset;
        // The existing page caches key entries by content and only use slot as a hint.
        if (uniform) {
            CHECK(uniform12(g, s->binding % MAX_BINDINGS, v->data, bytes, stamp12(v), &id, &offset));
            bytes = (bytes + 15) & ~15u;
        } else {
            if (s->kind != 0)
                return VK_ERROR_FEATURE_NOT_PRESENT;
            CHECK(raw12(g, s->binding % MAX_BINDINGS, v->data, bytes, stamp12(v), &id));
            Resource *r = &g->material->objects[id];
            id = r->source;
            offset = r->raw.offset;
        }
        *buffer = (VkDescriptorBufferInfo){g->material->objects[id].uniform.buffer, offset, bytes};
    }
    return VK_SUCCESS;
}

static const char *heap_name12(const Bound12 *v) {
    static const char *const names[] = {[DEFAULT12] = "default", [UPLOAD12] = "upload", [READBACK12] = "readback"};
    return !v->sampler[3] ? "copied" : v->heap->kind < 4 && names[v->heap->kind] ? names[v->heap->kind] : "custom";
}

// Says why buffer_descriptor12 refused a view. No pipeline means a heap descriptor.
__attribute__((cold, noinline))
static int refused_buffer12(const Gpu *g, const Pipeline12 *p, const Slot12 *s, uint32_t element,
                            const Bound12 *v, int rc) {
    const VkPhysicalDeviceLimits *l = &g->adapter->limits;
    const int uniform = s->type == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;
    const int typed = s->type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER ||
                      s->type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;
    const uint64_t align = typed ? l->minTexelBufferOffsetAlignment :
                           uniform ? l->minUniformBufferOffsetAlignment : l->minStorageBufferOffsetAlignment;
    const uint32_t most = uniform ? l->maxUniformBufferRange : l->maxStorageBufferRange;
    const Heap12 *h = v->sampler[3] ? v->heap : NULL;
    const uint64_t offset = h ? v->sampler[0] | ((uint64_t)v->sampler[1] << 32) : 0;
    const char *reason = !v->data ? "missing buffer" : !v->bytes ? "empty view" :
        v->bytes > most ? "view larger than the device takes" :
        !h ? (s->kind ? "writable view of a copied buffer" : "upload of a copied buffer") :
        h->retired ? "released heap" :
        h->kind != DEFAULT12 && !placed_upload12(h) ? "heap without a device buffer" :
        offset % align ? "unaligned view" : "view past the heap";
    const uint32_t count = count_failure12(p, reason, s->binding, 1);
    if (count == 1 || doubled12(count))
        fprintf(stderr, "compat vk12 refused buffer: %s rc=%d count=%u digest=%02x%02x%02x%02x binding=%u element=%u "
                "type=%u kind=%u dxgi=%u offset=%llu bytes=%u align=%llu heap=%s size=%llu element_words=%u\n",
                reason, rc, count, p ? p->digest[0] : 0, p ? p->digest[1] : 0, p ? p->digest[2] : 0,
                p ? p->digest[3] : 0, s->binding, element, s->type, s->kind, v->sampler[2],
                (unsigned long long)offset, v->bytes, (unsigned long long)align, heap_name12(v),
                h && !h->retired ? (unsigned long long)h->storage.size : 0,
                p && s->binding < p->layout->count ? p->layout->skew_unit[s->binding] : 0);
    return rc;
}

static int texel_descriptor12(Gpu *g, DescriptorBatch12 *batch, uint32_t dxgi, uint32_t type,
                              const VkDescriptorBufferInfo *buffer, VkBufferView *texel) {
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    if (!buffer->buffer) {
        *texel = VK_NULL_HANDLE;
        return VK_SUCCESS;
    }
    VkDeviceSize bytes = buffer->range;
    VkFormat format = dxgi_format12(dxgi);
    if (!format || !surface_formats12[dxgi].bytes ||
        bytes / surface_formats12[dxgi].bytes > limits->maxTexelBufferElements)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    // MoltenVK ends the process over a format that Metal lacks, such as R32G32B32.
#ifdef __APPLE__
    const int unsure = 1;
#else
    const int unsure = black_adreno_profile();
#endif
    if (unsure) {
        VkFormatProperties props;
        black_format_properties(g->physical, format, &props);
        VkFormatFeatureFlags need = type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER ?
            VK_FORMAT_FEATURE_UNIFORM_TEXEL_BUFFER_BIT : VK_FORMAT_FEATURE_STORAGE_TEXEL_BUFFER_BIT;
        if (!(props.bufferFeatures & need) ||
            (black_adreno_profile() && buffer->offset % limits->minTexelBufferOffsetAlignment))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    if (batch->views == batch->allocated) {
        uint32_t n = batch->allocated ? batch->allocated * 2 : 16;
        VkBufferView *list = realloc(batch->texels, n * sizeof(*list));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        batch->texels = list;
        batch->allocated = n;
    }
    VkBufferViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO,
        .format = format, .buffer = buffer->buffer, .offset = buffer->offset, .range = buffer->range};
    CHECK(vkCreateBufferView(g->device, &view, NULL, texel));
    batch->texels[batch->views++] = *texel;
    return VK_SUCCESS;
}

// Reads and writes of an image that stays in GENERAL change no layout, so the
// barriers of the program order them. See black_resident_barrier12.
static int table_access12(Gpu *g, Surface12 *s, uint32_t layer, uint32_t mip, VkImageLayout layout, int storage) {
    if (storage) {
        g->general_writes12 = 1;
        if (!free_order12() || s->layers != 1)
            return prepare_transfer12(g, s, layer, mip, layout, 0);
        // The first binding still waits for earlier uses, including copies
        // in GENERAL. Rebinding the same UAV between D3D12 barriers needs
        // no wait. A real layout change still ends the pass.
        const int repeat = s->uav_order && s->uav_order == g->order12;
        const int writes = g->tracked_writes12;
        CHECK(prepare_transfer12(g, s, layer, mip, layout, repeat));
        s->uav_order = g->order12;
        g->tracked_writes12 = writes;
        return VK_SUCCESS;
    }
    if (layout == VK_IMAGE_LAYOUT_GENERAL)
        g->general_reads12 = 1;
    // Array views can cover hundreds of subresources. Only a changed
    // layout needs a barrier or another visit from show_moved12.
    if (s->layers > 1 && s->layouts[layer * s->target.levels + mip] == layout)
        return VK_SUCCESS;
    // Changing to GENERAL for a read leaves nothing for other shaders to wait for.
    const int writes = g->tracked_writes12;
    CHECK(prepare_transfer12(g, s, layer, mip, layout, 1));
    g->tracked_writes12 = writes;
    return VK_SUCCESS;
}

static int sample_depth_part12(Gpu *g, Surface12 *s, uint32_t layer, uint32_t mip, VkImageLayout layout) {
    if (s->layouts[layer * s->target.levels + mip] == depth_state12(layout))
        return VK_SUCCESS;
    if (undefined_part12(s, mip, layer))
        CHECK(initialize_mips12(g, s, 1u << mip, layer));
    return prepare_transfer12(g, s, layer, mip, layout, 0);
}

// A sampled view can overlap the attachment through another name.
static int overlaps_depth12(const Surface12 *depth, const Surface12 *s, const uint32_t *d) {
    if (!depth || !s)
        return 0;
    if (s != depth->target.whole && (!s->slices || s->slices != depth->slices))
        return s == depth;
    return depth->target.mip - d[2] < d[3] && depth->target.slice - d[4] < d[5];
}

static int sampled_plane12(const uint32_t *d) {
    return d[0] == 22 || d[0] == 47 ? 2 : 1;
}

static VkImageLayout sampled_layout12(int planes) {
    if (planes == 1)
        return VK_IMAGE_LAYOUT_DEPTH_READ_ONLY_STENCIL_ATTACHMENT_OPTIMAL;
    if (planes == 2)
        return VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_STENCIL_READ_ONLY_OPTIMAL;
    return VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
}

static int sample_layout12(Gpu *g, Surface12 *s, int storage, VkImageLayout *layout) {
    mark_read12(g, s);
    if (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) {
        if (storage)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
            CHECK(initialize_mips12(g, s, 1, 0));
        if (s->target.layout != *layout)
            end_draw(g);
        else if (mixed_depth12(*layout))
            return VK_SUCCESS;
        transition_depth12(g, &s->target, dsv_range12(s), *layout);
        return VK_SUCCESS;
    }
    *layout = table_layout12(s, storage);
    if (s->missing_mips || s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
        CHECK(initialize_mips12(g, s, s->missing_mips ? s->missing_mips : 1, 0));
    return table_access12(g, s, 0, 0, *layout, storage);
}

static int image_descriptor12(Gpu *g, const Bound12 *item, int storage, VkDescriptorImageInfo *info) {
    Surface12 *s = item->surface;
    const uint32_t *d = item->sampler;
    const int attached = overlaps_depth12(g->draw_depth12, s, d);
    const int conflict = attached && !(g->depth_read12 & sampled_plane12(d));
    // A table can still name a bound output, which no shader may read.
    if (g->null12 && (!s || selected_color12(g, s) || conflict)) {
        *info = (VkDescriptorImageInfo){
            .imageLayout = storage ? VK_IMAGE_LAYOUT_GENERAL : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
        return VK_SUCCESS;
    }
    if (!s || selected_color12(g, s) || conflict)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t level = d[2], levels = d[3], first = d[4], layers = d[5];
    if (storage && d[1] == 8 && !g->sliced3d && layers != mip_size(s->extent.depth, level))
        return bind_slice12(g, s, d, info);
    CHECK(shader_image_view12(g, s, d, d[8], d[9], &info->imageView));
    mark_read12(g, s);
    if (depth_image12(s))
        info->imageLayout = attached ? sampled_layout12(g->depth_read12) : shader_layout12(s);
    if (s->slices) {
        // The view covers several attachment slices. Each one keeps its layout.
        for (uint32_t l = first; l < first + layers; ++l) {
            Surface12 *slice = s->slices->list[l];
            if (!slice || selected_color12(g, slice))
                return VK_ERROR_INITIALIZATION_FAILED;
            CHECK(sample_layout12(g, slice, storage, &info->imageLayout));
        }
        return VK_SUCCESS;
    }
    if (depth_parts12(s)) {
        if (storage)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        for (uint32_t l = first; l < first + layers; ++l)
            for (uint32_t m = level; m < level + levels; ++m)
                CHECK(sample_depth_part12(g, s, l, m, info->imageLayout));
        return VK_SUCCESS;
    }
    if (s->layers == 1)
        return sample_layout12(g, s, storage, &info->imageLayout);
    info->imageLayout = table_layout12(s, storage);
    for (uint32_t l = first; l < first + layers; ++l)
        for (uint32_t m = level; m < level + levels; ++m)
            CHECK(table_access12(g, s, l, m, info->imageLayout, storage));
    return VK_SUCCESS;
}

// Names an image without touching it, since its memory belongs to another one.
static int spare_descriptor12(Gpu *g, const Bound12 *item, int storage, VkDescriptorImageInfo *info) {
    Surface12 *s = item->surface;
    const uint32_t *d = item->sampler;
    if (storage && d[1] == 8 && !g->sliced3d && d[5] != mip_size(s->extent.depth, d[2]))
        return image_descriptor12(g, item, storage, info);
    mark_read12(g, s);
    info->imageLayout = storage ? VK_IMAGE_LAYOUT_GENERAL :
        s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL :
                                                                 VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    return shader_image_view12(g, s, d, d[8], d[9], &info->imageView);
}

// A new view or buffer can get the handle of a destroyed one, so destroying it
// ends the life of the keys that name it. Two handles can share a slot of the
// table, which only writes a set again. A recycled pool ends its own sets.
static int lasts12(Gpu *g, const Pipeline12 *p, SetEntry12 *e) {
    if (e->resets != e->pool->resets || e->views < g->floor12)
        return 0;
    if (e->views == g->view_epoch12)
        return 1;
    for (uint32_t i = 0; i < e->count; ++i) {
        const DescriptorKey12 *key = &e->keys[i];
        const VkDescriptorType type = p->layout->slots[key->binding].type;
        const int image = type <= VK_DESCRIPTOR_TYPE_STORAGE_IMAGE;
        if (*expired12(g, image ? (uint64_t)key->image.imageView : (uint64_t)key->buffer.buffer) > e->views ||
            (image && *expired12(g, (uint64_t)key->image.sampler) > e->views))
            return 0;
    }
    e->views = g->view_epoch12;
    return 1;
}

static int live_set12(Gpu *g, const Pipeline12 *p, SetEntry12 *e, int lasting) {
    return e->set && (e->batch == g->batch || (lasting && lasts12(g, p, e)));
}

// For tests: the sets that a later batch can still use.
uint32_t black_lasting_sets12(Gpu *g, const Pipeline12 *p) {
    const SetCache12 *c = p->layout->fixed.cache;
    uint32_t n = 0;
    for (uint32_t i = 0; c && i < c->size; ++i)
        n += c->entries[i].set && lasts12(g, p, &c->entries[i]);
    return n;
}

static SetCache12 *set_cache12(Pipeline12 *p, unsigned index) {
    Sets12 *own = sets12(p, index);
    SetCache12 *c = own->cache;
    if (c)
        return c;
    c = calloc(1, sizeof(*c));
    if (!c)
        return NULL;
    c->entries = calloc(MIN_SETS12, sizeof(*c->entries));
    if (!c->entries) {
        free(c);
        return NULL;
    }
    c->size = MIN_SETS12;
    return own->cache = c;
}

static SetEntry12 *set_ways12(const SetCache12 *c, uint32_t hash) {
    return &c->entries[((uint64_t)hash * (c->size / SET_WAYS12) >> 32) * SET_WAYS12];
}

// The entry to replace: a dead one, or the one unused for longest.
static SetEntry12 *set_victim12(Gpu *g, const Pipeline12 *p, const SetCache12 *c, uint32_t hash, int lasting) {
    SetEntry12 *ways = set_ways12(c, hash), *oldest = ways;
    for (unsigned i = 0; i < SET_WAYS12; ++i) {
        if (!live_set12(g, p, &ways[i], lasting))
            return &ways[i];
        if (ways[i].batch < oldest->batch)
            oldest = &ways[i];
    }
    return oldest;
}

// The position comes from the top bits, so the entries of one prefix divide
// between two and always fit.
static int grow_sets12(SetCache12 *c) {
    SetEntry12 *entries = calloc(c->size * 2, sizeof(*entries));
    if (!entries)
        return 0;
    SetEntry12 *old = c->entries;
    uint32_t n = c->size;
    c->last = NULL;
    c->entries = entries;
    c->size = n * 2;
    for (uint32_t i = 0; i < n; ++i) {
        SetEntry12 *to = set_ways12(c, old[i].hash);
        while (old[i].set && to->set)
            ++to;
        if (old[i].set)
            *to = old[i];
        else
            free(old[i].keys);
    }
    free(old);
    return 1;
}

static uint64_t fold12(uint64_t a, uint64_t b) {
    const unsigned __int128 n = (unsigned __int128)a * b;
    return (uint64_t)n ^ (uint64_t)(n >> 64);
}

static int bind_one12(Gpu *g, Pipeline12 *p, unsigned index, const Write12 *items, uint32_t count,
                      VkDescriptorSet *out) {
    const Layout12 *l = p->layout;
    SetCache12 *c = set_cache12(p, index);
    if (!c)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int lasting = lasting_set12(p, index);
    if (count > c->capacity) {
        DescriptorKey12 *keys = realloc(c->scratch, sizeof(*keys) * count);
        if (!keys)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        c->scratch = keys;
        c->capacity = count;
    }
    uint32_t n = 0;
    uint64_t outputs = p->graphics.count;
    for (uint32_t i = 0; i < count; ++i) {
        const Write12 *w = &items[i];
        if (w->binding >= l->count)
            return VK_ERROR_INITIALIZATION_FAILED;
        const Slot12 *s = &l->slots[w->binding];
        if (index && !s->stage && (s->type == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE ||
            s->type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER || s->type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER) &&
            ++outputs > g->adapter->limits.maxFragmentCombinedOutputResources)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (set_index12(s) != index)
            continue;
        if (w->element >= l->capacity[w->binding])
            return VK_ERROR_INITIALIZATION_FAILED;
        DescriptorKey12 *key = &c->scratch[n++];
        memset(key, 0, sizeof(*key));
        key->binding = w->binding;
        key->element = w->element;
        const Bound12 *item = &w->item;
        if (s->type == VK_DESCRIPTOR_TYPE_SAMPLER) {
            uint32_t id;
            CHECK(sampler12(g, item->sampler, &id));
            key->image.sampler = g->material->objects[id].sampler;
        } else if (s->type == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE || s->type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE) {
            const int storage = s->type == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE;
            // An array can name images that no shader reads.
            const int spare = l->capacity[w->binding] > 1 && item->surface && vacant12(item->surface);
            int rc = spare ? spare_descriptor12(g, item, storage, &key->image)
                           : image_descriptor12(g, item, storage, &key->image);
            if (rc) {
                const Surface12 *v = item->surface;
                const uint32_t *d = item->sampler;
                if (count_failure12(p, "image", s->binding, 1) == 1)
                    fprintf(stderr, "compat vk12 image rc=%d stage=%u binding=%u element=%u type=%u "
                        "resource=%u vk=%u view=%u dim=%u mip=%u+%u layer=%u+%u usage=%x\n",
                        rc, s->stage, s->binding, w->element, s->type, v ? v->format12 : 0,
                        v ? v->format : 0, d[0], d[1], d[2], d[3], d[4], d[5], v ? v->usage : 0);
                return rc;
            }
        } else {
            const int rc = buffer_descriptor12(g, s, item, &key->buffer);
            if (rc)
                return refused_buffer12(g, p, s, w->element, item, rc);
            if (!index && l->moves[w->binding]) {
                if (key->buffer.offset > UINT32_MAX)
                    return VK_ERROR_FEATURE_NOT_PRESENT;
                c->offsets[l->moves[w->binding] - 1] = (uint32_t)key->buffer.offset;
                key->buffer.offset = 0;
            }
            key->format = item->sampler[2];
        }
    }
    size_t bytes = n * sizeof(*c->scratch);
    // Constants can move without changing the set. Compare the resolved handles
    // after all resource accesses and dynamic offsets have been recorded.
    SetEntry12 *last = c->last;
    if (last && last->set && last->batch == g->batch && last->count == n &&
        (!bytes || !memcmp(last->keys, c->scratch, bytes))) {
        ++g->stats.frame.set_hits;
        ++g->stats.frame.set_repeats;
        *out = last->set;
        return VK_SUCCESS;
    }
    // Mix the handles and offsets independently. Only the last multiply
    // depends on the previous descriptor. A hit still compares every byte.
    uint64_t mixed = 0xe7037ed1a0b428dbu;
    for (uint32_t i = 0; i < n; ++i) {
        uint64_t words[5];
        _Static_assert(sizeof(words) == sizeof(*c->scratch), "descriptor key size");
        memcpy(words, &c->scratch[i], sizeof(words));
        uint64_t a = fold12(words[0] ^ 0xe7037ed1a0b428dbu, words[2] ^ 0xa0761d6478bd642fu);
        uint64_t b = fold12(words[1] ^ 0x8ebc6af09c88c6e3u, words[3] ^ 0x589965cc75374cc3u);
        mixed = fold12(mixed ^ a ^ b, words[4] ^ 0x1d8e4e27c47d124fu);
    }
    const uint32_t hash = (uint32_t)(mixed ^ mixed >> 32);
    SetEntry12 *entry = set_ways12(c, hash);
    for (unsigned i = 0; i < SET_WAYS12; ++i, ++entry) {
        if (entry->hash == hash && entry->count == n &&
            (!bytes || !memcmp(entry->keys, c->scratch, bytes)) && live_set12(g, p, entry, lasting)) {
            entry->batch = entry->pool->batch = g->batch;
            if (!index)
                c->last = entry;
            ++g->stats.frame.set_hits;
            *out = entry->set;
            return VK_SUCCESS;
        }
    }
    entry = set_victim12(g, p, c, hash, lasting);
    while (lasting && c->size < MAX_SETS12 && live_set12(g, p, entry, lasting) &&
           entry->batch + 2 > g->batch && grow_sets12(c))
        entry = set_victim12(g, p, c, hash, lasting);
    // One set used by every frame keeps its whole pool. Start again rather
    // than let sets that are no longer used accumulate behind it.
    if (lasting && c->pools >= MAX_SET_POOLS12) {
        c->pools = 0;
        for (uint32_t i = 0; i < c->size; ++i)
            c->entries[i].set = VK_NULL_HANDLE;
    }
    ++g->stats.frame.sets;
    VkDescriptorSet set;
    DescriptorBatch12 *batch;
    CHECK(next_set12(p, index, &batch, &set));
    enum { CHUNK = 64 };
    VkWriteDescriptorSet writes[CHUNK];
    VkBufferView texels[CHUNK];
    for (uint32_t i = 0; i < n; ++i) {
        DescriptorKey12 *key = &c->scratch[i];
        const Slot12 *s = &l->slots[key->binding];
        uint32_t j = i % CHUNK;
        writes[j] = (VkWriteDescriptorSet){.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            .dstSet = set, .dstBinding = key->binding, .dstArrayElement = key->element,
            .descriptorCount = 1, .descriptorType = layout_type12(l, key->binding)};
        if (s->type <= VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
            writes[j].pImageInfo = &key->image;
        else if (s->type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER ||
                 s->type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER) {
            int rc = texel_descriptor12(g, batch, key->format, s->type, &key->buffer, &texels[j]);
            if (rc) {
                if (count_failure12(p, "texel", s->binding, 1) == 1)
                    fprintf(stderr, "compat vk12 texel rc=%d binding=%u element=%u dxgi=%u bytes=%llu max=%u\n",
                        rc, s->binding, key->element, key->format, (unsigned long long)key->buffer.range,
                        g->adapter->limits.maxTexelBufferElements);
                return rc;
            }
            writes[j].pTexelBufferView = &texels[j];
        } else
            writes[j].pBufferInfo = &key->buffer;
        if (j + 1 == CHUNK || i + 1 == n)
            vkUpdateDescriptorSets(g->device, j + 1, writes, 0, NULL);
    }
    // Transfer ownership of the scratch block. Eviction never recycles a
    // descriptor set or buffer view until the submission fence has signalled.
    DescriptorKey12 *old = entry->keys;
    uint32_t reusable = entry->count;
    *entry = (SetEntry12){set, batch, g->batch, g->view_epoch12, batch->resets, n, hash, c->scratch};
    if (!index)
        c->last = entry;
    c->scratch = old;
    c->capacity = reusable;
    *out = set;
    return VK_SUCCESS;
}

#include "resident12.h"

// Keep all stage ranges in one command. Uniform backing buffers are still
// used for large constants and programs with a non-standard register layout.
static int push_roots12(Gpu *g, const Pipeline12 *p, const Write12 *items, uint32_t count) {
    const Layout12 *l = p->layout;
    uint32_t roots[32] = {0};
    VkShaderStageFlags written = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const Write12 *w = &items[i];
        if (w->binding >= l->count)
            return VK_ERROR_INITIALIZATION_FAILED;
        const Slot12 *s = &l->slots[w->binding];
        if (s->heap != 3)
            continue;
        unsigned offset = s->stride & 255, bytes = s->stride >> 8;
        if (!w->item.data || w->item.bytes != bytes || w->element)
            return VK_ERROR_INITIALIZATION_FAILED;
        memcpy(roots + offset / 4, w->item.data, bytes);
        written |= stage12[s->stage];
    }
    if (written != l->push_stages)
        return VK_ERROR_INITIALIZATION_FAILED;
    vkCmdPushConstants(g->cmd, l->handle, written, 0, l->push_bytes, roots);
    return VK_SUCCESS;
}

uint32_t black_push_bytes12(const Gpu *g) {
    const uint32_t bytes = g->adapter->limits.maxPushConstantsSize;
    return bytes < MAX_SKEWS12 ? bytes : MAX_SKEWS12;
}

// The bytes that a pipeline can push, or zero if the device takes any offset.
uint32_t black_skew_bytes12(const Gpu *g) {
    return black_resident_skew12(g) ? black_push_bytes12(g) : 0;
}

// D3D12 starts a view at any element. Move those that the device cannot start
// there back to an aligned offset and note what the shader has to skip. Returns
// zero if there is none, and then the pipeline has no trace of this.
__attribute__((cold, noinline))
static int move_items12(const Gpu *g, Pipeline12 *p, Write12 *items, uint32_t count,
                        uint8_t skews[MAX_SKEWS12]) {
    const Layout12 *l = p->layout;
    int skewed = 0;
    for (uint32_t i = 0; i < count; ++i) {
        Write12 *w = &items[i];
        if (w->binding >= l->count || !l->skew_at[w->binding] || !w->item.sampler[3] ||
            !(w->item.sampler[0] & l->skew_mask[w->binding]) || w->element >= l->slots[w->binding].count)
            continue;
        Bound12 moved = w->item;
        const uint32_t skew = skew_buffer12(g, l->slots[w->binding].type, &moved);
        // A root view of 16-byte elements can start inside one. Leave it to fail.
        if (!skew || skew % l->skew_unit[w->binding])
            continue;
        if (!p->moved) {
            p->moved = 1;
            fprintf(stderr, "compat vk12 moved view digest=%02x%02x%02x%02x binding=%u element=%u type=%u offset=%llu "
                    "bytes=%u skew=%u heap=%s\n", p->digest[0], p->digest[1], p->digest[2], p->digest[3], w->binding,
                    w->element, l->slots[w->binding].type,
                    (unsigned long long)(w->item.sampler[0] | (uint64_t)w->item.sampler[1] << 32), w->item.bytes, skew,
                    heap_name12(&w->item));
        }
        if (!skewed)
            memset(skews, 0, l->skew_bytes);
        skewed = 1;
        w->item = moved;
        skews[l->skew_at[w->binding] - 1 + w->element] = (uint8_t)skew;
    }
    return skewed;
}

// Almost every view is aligned, so a draw only looks at the low bits of each.
static inline int skew_items12(const Gpu *g, Pipeline12 *p, Write12 *items, uint32_t count,
                               uint8_t skews[MAX_SKEWS12]) {
    const Layout12 *l = p->layout;
    uint32_t odd = 0;
    if (l->skew_bytes)
        for (uint32_t i = 0; i < count; ++i)
            if (items[i].binding < l->count)
                odd |= items[i].item.sampler[0] & l->skew_mask[items[i].binding];
    return __builtin_expect(odd != 0, 0) ? move_items12(g, p, items, count, skews) : 0;
}

// Sets written and reused since the last frame report.
void black_sets12(const Gpu *g, uint32_t out[3]) {
    out[0] = g->stats.frame.sets;
    out[1] = g->stats.frame.set_hits;
    out[2] = g->stats.frame.set_repeats;
}

// For tests: 1 if a pass is open, 2 if it has a depth, 4 if it keeps it, and from
// bit eight what it leaves in memory.
int black_open_pass12(const Gpu *g) {
    if (!g->tiles.begin)
        return -1;
    return g->rendering ? 1 | !!g->draw_depth12 << 1 | g->tiles.depth_kept << 2 | (int)(g->tiles.idle << 8) : 0;
}

static int bind_set12(Gpu *g, Pipeline12 *p, Resident12 *const *heaps, const Write12 *items, uint32_t count,
                      VkDescriptorSet *sets, unsigned keep_indexed) {
    if (p->layout->resident) {
        if (!heaps)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(show_images12(g));
        for (unsigned side = 0; side < 2; ++side)
            CHECK(bind_resident12(g, heaps[side], &sets[1 + side]));
    }
    if (!p->layout->active_sets)
        return VK_SUCCESS;
    CHECK(material(g));
    for (unsigned index = 0; index < 2; ++index)
        if ((p->layout->active_sets & (1u << index)) && !(index == 1 && keep_indexed))
            CHECK(bind_one12(g, p, index, items, count, &sets[index]));
    return VK_SUCCESS;
}

// Consecutive commands often share the layout and the sets of the heaps.
static void bind_sets12(Gpu *g, const Layout12 *l, VkPipelineBindPoint point, const VkDescriptorSet sets[SETS12]) {
    _Static_assert(VK_PIPELINE_BIND_POINT_GRAPHICS == 0 && VK_PIPELINE_BIND_POINT_COMPUTE == 1, "bound12 index");
    __typeof__(&g->bound12[0]) b = &g->bound12[point];
    const uint32_t moves = sets[0] ? l->move_count : 0;
    const uint32_t *offsets = moves ? l->fixed.cache->offsets : NULL;
    // Another layout takes away the sets of the previous one.
    if (b->cmd != g->cmd || b->batch != g->batch || b->layout != l->handle || trial_off12(TRIAL_BOUND12)) {
        memset(b, 0, sizeof(*b));
        b->cmd = g->cmd;
        b->batch = g->batch;
        b->layout = l->handle;
    }
    uint32_t fresh = 0;
    for (unsigned i = 0; i < SETS12; ++i)
        if (sets[i] && (sets[i] != b->sets[i] || (!i && moves && memcmp(b->offsets, offsets, moves * sizeof(*offsets)))))
            fresh |= 1u << i;
    while (fresh) {
        const unsigned first = __builtin_ctz(fresh), count = __builtin_ctz(~(fresh >> first));
        vkCmdBindDescriptorSets(g->cmd, point, l->handle, first, count, sets + first, first ? 0 : moves,
                                first ? NULL : offsets);
        memcpy(b->sets + first, sets + first, count * sizeof(*sets));
        fresh &= ~(((1u << count) - 1) << first);
    }
    if (moves)
        memcpy(b->offsets, offsets, moves * sizeof(*offsets));
}

static void push_skews12(Gpu *g, const Layout12 *l, const uint8_t *skews) {
    vkCmdPushConstants(g->cmd, l->handle, l->skew_stages, l->skew_base, l->skew_bytes, skews);
}

// The first variant of a compute pipeline has aligned views, and the second does not.
static int compute_variant12(Gpu *g, Pipeline12 *p, int skewed, Variant **out) {
    Variant *v = p->variants;
    if (skewed && !v->next) {
        if (g->pipeline_count12 == MAX_PIPELINES12)
            return VK_ERROR_TOO_MANY_OBJECTS;
        Job12 *job = calloc(1, sizeof(*job));
        if (!job)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        job->skewed = 1;
        int rc = submit_variant12(p, &job->variant);
        if (rc) {
            free(job);
            return rc;
        }
        ++g->pipeline_count12;
        v->next = &job->variant;
    }
    *out = skewed ? v->next : v;
    return wait_variant12(*out);
}

static uint32_t pso_digits12(const Pipeline12 *p) {
    return (uint32_t)p->digest[0] << 24 | p->digest[1] << 16 | p->digest[2] << 8 | p->digest[3];
}

static Pipeline12 *swapped12(Pipeline12 *p) {
    Pipeline12 *swap = p->swaps ? p->swaps[trial_swap12()] : NULL;
    return swap ? swap : p;
}

// The shader writes one color to each texel of an unbroken grid. The actual
// dispatch must cover exactly one mip of the same view. Indirect arguments,
// resident descriptors and subresource windows stay on the compute path.
static int whole_grid12(Gpu *g, const Pipeline12 *p, const Write12 *items, uint32_t count,
                        const uint32_t groups[3]) {
    const uint32_t *tile = p->grid.extent;
    // Different red and alpha values can add the read-only table for A8.
    if (count != 1 && !(p->grid.ones && count == 2 && p->layout->count == 2 && items[1].binding == 1 &&
                        p->layout->slots[1].type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER))
        return 0;
    if (g->indirect.args || groups[2] != 1 || p->swaps || items[0].binding || items[0].element ||
        !p->layout->count || p->layout->slots[0].type != VK_DESCRIPTOR_TYPE_STORAGE_IMAGE ||
        g->slice_copies || times12() != 1 || trial_off12(TRIAL_GRID12))
        return 0;
    const Surface12 *s = items[0].item.surface;
    const uint32_t *d = items[0].item.sampler;
    if (!s || !s->target.image || s->sparse || s->inactive || s->target.slice || s->target.whole ||
        s->type != VK_IMAGE_TYPE_2D || s->samples != VK_SAMPLE_COUNT_1_BIT ||
        !(s->usage & VK_IMAGE_USAGE_TRANSFER_DST_BIT) || !(s->usage & VK_IMAGE_USAGE_STORAGE_BIT) ||
        d[0] != s->format12 || (d[1] != 4 && d[1] != 5) || d[2] >= s->target.levels || d[3] != 1 ||
        d[5] != tile[2] || d[6] != VK_IMAGE_USAGE_STORAGE_BIT || d[8] || d[9])
        return 0;
    // A color other than zero must be exact in the unmodified view. The
    // storage shader might otherwise remap channels or convert integers.
    if (p->grid.ones && !((s->format12 == 28 && s->format == VK_FORMAT_R8G8B8A8_UNORM) ||
                          (s->format12 == 10 && s->format == VK_FORMAT_R16G16B16A16_SFLOAT) ||
                          (s->format12 == 2 && s->format == VK_FORMAT_R32G32B32A32_SFLOAT)))
        return 0;
    const uint32_t layers = s->slices ? s->slices->count : s->layers;
    if (d[4] >= layers || d[5] > layers - d[4])
        return 0;
    if (s->slices)
        for (uint32_t i = d[4]; i < d[4] + d[5]; ++i) {
            const Surface12 *layer = s->slices->list[i];
            if (!layer || layer->inactive || layer->target.image != s->target.image || layer->target.slice != i)
                return 0;
        }
    return (uint64_t)groups[0] * tile[0] == mip_size(s->extent.width, d[2]) &&
           (uint64_t)groups[1] * tile[1] == mip_size(s->extent.height, d[2]);
}

int black_dispatch_spirv12(Gpu *g, Pipeline12 *p, Resident12 *const *heaps, const uint32_t *starts,
                            Write12 *items, uint32_t count, const uint32_t groups[3]) {
    if (!g || !p || p->gpu != g || p->targets.samples || !(g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT))
        return VK_ERROR_INITIALIZATION_FAILED;
    for (unsigned i = 0; i < 3; ++i)
        if (groups[i] > g->adapter->limits.maxComputeWorkGroupCount[i])
            return VK_ERROR_FEATURE_NOT_PRESENT;
    uint8_t skews[MAX_SKEWS12];
    const int skewed = skew_items12(g, p, items, count, skews);
    Variant *variant;
    CHECK(compute_variant12(g, swapped12(p), skewed, &variant));
    CHECK(begin(g));
    end_draw(g);
    select_surface(g, NULL, NULL);
    if (capture_dir12()) {
        char name[12];
        snprintf(name, sizeof(name), "%02x%02x%02x%02x", p->digest[0], p->digest[1], p->digest[2], p->digest[3]);
        CHECK(capture_images12(g, name));
    }
    VkDescriptorSet sets[SETS12] = {0};
    int rc = bind_set12(g, p, heaps, items, count, sets, 0);
    if (rc) {
        discard_slices12(g);
        return rc;
    }
    bind_sets12(g, p->layout, VK_PIPELINE_BIND_POINT_COMPUTE, sets);
    if (p->layout->push_bytes)
        CHECK(push_roots12(g, p, items, count));
    if (p->layout->start_bytes)
        vkCmdPushConstants(g->cmd, p->layout->handle, p->layout->start_stages,
                           p->layout->start_base, p->layout->start_bytes, starts);
    if (skewed)
        push_skews12(g, p->layout, skews);
    ++g->stats.frame.pipelines;
    vkCmdBindPipeline(g->cmd, VK_PIPELINE_BIND_POINT_COMPUTE, variant->pipeline);
    if (gpu_gap_enabled)
        gpu_pso_bound = pso_digits12(p);
    skip_pso12 = pso_digits12(p);
    if (p->grid.extent[0] && whole_grid12(g, p, items, count, groups)) {
        const uint32_t *d = items[0].item.sampler;
        float color[4];
        for (unsigned c = 0; c < 4; ++c)
            color[c] = (float)((p->grid.ones >> c) & 1);
        Surface12 *s = items[0].item.surface;
        if (s->slices) {
            for (uint32_t i = d[4]; i < d[4] + d[5] && !rc; ++i)
                rc = black_clear_layers12(g, s->slices->list[i], color, d[2], 0, 1, NULL, 0);
        } else {
            rc = black_clear_layers12(g, s, color, d[2], d[4], d[5], NULL, 0);
        }
    } else {
        issue_dispatch12(g, groups[0], groups[1], groups[2]);
    }
    skip_pso12 = 0;
    if (rc)
        return rc;
    g->resident_writes12 |= p->layout->resident_writes;
    if (g->slice_copies)
        finish_slices12(g);
    return VK_SUCCESS;
}

// Returns the variant for these strides, compiling it on a worker if it is new.
static int find_variant12(Gpu *g, Pipeline12 *p, const Stream *streams, enum Targets12 targets, int skewed,
                          Variant **out) {
    for (Variant *v = p->variants; v; v = v->next) {
        if (((Job12 *)v)->targets != targets || ((Job12 *)v)->skewed != skewed)
            continue;
        if (v->loose && takes_strides12(v, streams, g->adapter->limits.maxVertexInputBindingStride)) {
            *out = v;
            return VK_SUCCESS;
        }
        uint32_t mask = v->slots;
        if (v->loose)
            continue;
        while (mask) {
            uint32_t i = __builtin_ctz(mask);
            if (streams[i].stride != v->strides[i])
                break;
            mask &= mask - 1;
        }
        if (!mask) {
            *out = v;
            return VK_SUCCESS;
        }
    }
    if (g->pipeline_count12 == MAX_PIPELINES12)
        return VK_ERROR_TOO_MANY_OBJECTS;
    Variant *v = calloc(1, sizeof(Job12));
    if (!v)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    ((Job12 *)v)->targets = targets;
    ((Job12 *)v)->skewed = skewed;
    int rc = graphics_variant12(p, streams, v);
    if (rc) {
        free(v);
        return rc;
    }
    ++g->pipeline_count12;
    v->next = p->variants;
    p->variants = v;
    *out = v;
    return VK_SUCCESS;
}

static int select_variant12(Gpu *g, Pipeline12 *p, const Stream *streams, enum Targets12 targets, int skewed) {
    Variant *v;
    CHECK(find_variant12(g, p, streams, targets, skewed, &v));
    CHECK(wait_variant12(v));
    promote_variant12(v);
    g->draw->active = v;
    return VK_SUCCESS;
}

static int depth_sampled12(const Pipeline12 *p, const Write12 *items, uint32_t count, const Surface12 *depth, int planes) {
    for (uint32_t i = 0; i < count; ++i) {
        const Surface12 *s = items[i].item.surface;
        if (items[i].binding >= p->layout->count || !s ||
            p->layout->slots[items[i].binding].type != VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE)
            continue;
        const uint32_t *d = items[i].item.sampler;
        if ((planes & sampled_plane12(d)) && overlaps_depth12(depth, s, d))
            return 1;
    }
    return 0;
}

// Games composite an effect without a depth image between two groups of draws
// that have one, on the same color. Attachments cannot change inside a pass, so
// a tiler would write the color out and read it back. Draw it next to the depth
// that the pass has or is about to need, with a variant that ignores it.
static Surface12 *joined_depth12(Gpu *g, Pipeline12 *p, const Write12 *items, uint32_t count,
                                 const Stream *streams, const Surface12 *target, unsigned keep_indexed,
                                 int skewed) {
    const Graphics12 *r = &p->graphics;
    const struct Draw *d = g->draw;
    if (!g->tiles.join || !g->tiles.begin || !target || r->count != 1 || r->samples != 1 ||
        r->depth > 1 || r->stencil || keep_indexed || p->layout->active_sets & 2)
        return NULL;
    int open = g->rendering == 2 && d->spirv12 && g->draw_surface == target && !g->colors12.count;
    Surface12 *s = open ? g->draw_depth12 : g->tiles.ahead;
    if (!s || s == target || s->samples != 1 || s->layers != 1 || target->layers != 1 ||
        s->extent.width != target->extent.width || s->extent.height != target->extent.height || !s->target.view)
        return NULL;
    // A bound heap can name the depth without telling which draw reads it.
    if ((p->layout->resident && s->resident) || depth_sampled12(p, items, count, s, 3))
        return NULL;
    if (!p->joined.samples) {
        p->joined = p->targets;
        p->joined.depth = s->format;
    }
    Variant *v;
    // Speculative variants must leave room for the ones that draws need.
    if (p->joined.depth != s->format || g->pipeline_count12 > MAX_PIPELINES12 / 2 ||
        find_variant12(g, p, streams, JOINED12, skewed, &v))
        return NULL;
    warm_variant12(v);
    return atomic_load_explicit(&((Job12 *)v)->result, memory_order_acquire) == VK_SUCCESS ? s : NULL;
}

int black_bind_spirv12(Gpu *g, Pipeline12 *p, Resident12 *const *heaps, const uint32_t *starts,
                        Write12 *items, uint32_t count, const Stream *streams, Surface12 *target, Surface12 *depth,
                        Surface12 *const *extra, uint32_t program, uint32_t keep_indexed, uint32_t slice,
                        uint32_t missing) {
    if (!g || !p || p->gpu != g || !p->targets.samples || !program || program > MAX_PROGRAMS12)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    if (!g->draw)
        g->draw = calloc(1, sizeof(*g->draw));
    if (!g->draw)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (gpu_gap_enabled)
        gpu_pso_bound = pso_digits12(p);
    const Graphics12 *r = &p->graphics;
    // `target` can be another image of the pass when nothing binds the first color.
    const int first = r->count && r->formats[0] && !(missing & 1);
    uint32_t absent = r->depth_format && !depth ? NO_DEPTH12 : 0;
    if (depth)
        absent |= (missing & 2 ? READ_DEPTH12 : 0) | (missing & 4 ? READ_STENCIL12 : 0);
    for (uint32_t i = 0; i < r->count; ++i)
        if (r->formats[i] && !(i ? extra[i - 1] != NULL : first))
            absent |= 1u << i;
    if (depth && (!r->depth_format || depth->format != attachment_format12(g->adapter, r->depth_format))) {
        if (new_failure12(p, "depth"))
            fprintf(stderr, "compat vk12 depth expected=%u vk=%u actual=%u vk=%u\n", r->depth_format,
                attachment_format12(g->adapter, r->depth_format), depth ? depth->format12 : 0,
                depth ? depth->format : 0);
        return pipeline_failure12(p, "depth", VK_ERROR_FORMAT_NOT_SUPPORTED);
    }
    if (first && target && target->swizzled && r->formats[0] != 87)
        CHECK(own_image12(g, target));
    for (uint32_t i = 1; i < r->count; ++i)
        if (extra[i - 1])
            CHECK(own_image12(g, extra[i - 1]));
    int swap = first && (!target || target->swizzled);
    uint32_t primary = swap ? display_format12(g, r->formats[0]) : r->formats[0];
    enum Targets12 kind = primary != r->formats[0] ? DISPLAY12 : GAME12;
    if (kind == DISPLAY12) {
        int rc = presentation_targets12(p, primary);
        if (rc)
            return pipeline_failure12(p, "presentation", rc);
    }
    if (absent) {
        int rc = partial_targets12(p, absent, primary, &kind);
        if (rc)
            return pipeline_failure12(p, "partial", rc);
    }
    uint8_t skews[MAX_SKEWS12];
    int skewed = skew_items12(g, p, items, count, skews);
    if (!skewed && any_views12(p) && !trial_off12(TRIAL_VIEWS12)) {
        memset(skews, 0, p->layout->skew_bytes);
        skewed = 1;
    }
    Surface12 *joined = depth || kind ? NULL :
        joined_depth12(g, p, items, count, streams, target, keep_indexed, skewed);
    if (joined) {
        depth = joined;
        kind = JOINED12;
    }
    int variant = select_variant12(g, p, streams, kind, skewed);
    if (variant) {
        for (uint32_t i = 0; i < p->attributes && new_failure12(p, "variant"); ++i) {
            uint32_t slot = p->attrs[i].slot;
            if (slot < STREAMS)
                fprintf(stderr, "compat vk12 slot=%u stride=%u\n", slot, streams[slot].stride);
        }
        return pipeline_failure12(p, "variant", variant);
    }
    CHECK(begin(g));

    VkExtent3D size = target ? target->extent : depth && !first ? depth->extent : g->extent;
    if (!depth && (!r->count || (!first && !target))) {
        // The viewport and scissor bound fragments in a UAV-only draw.
        // Reuse one zero-attachment framebuffer across viewport changes.
        const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
        if (!(limits->framebufferNoAttachmentsSampleCounts & r->samples))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        size = (VkExtent3D){limits->maxFramebufferWidth, limits->maxFramebufferHeight, 1};
    }
    // A pass covers what all its attachments share.
    int uneven = 0;
    const VkExtent3D whole = size;
    for (uint32_t i = 0; i <= r->count; ++i) {
        const Surface12 *s = i == r->count ? depth : i ? extra[i - 1] : target;
        if (!s || (i < r->count && !r->formats[i]))
            continue;
        uneven |= s->extent.width != whole.width || s->extent.height != whole.height;
        size.width = s->extent.width < size.width ? s->extent.width : size.width;
        size.height = s->extent.height < size.height ? s->extent.height : size.height;
    }
    if (!size.width || !size.height)
        return VK_ERROR_INITIALIZATION_FAILED;
    TileTargets next = {.layout = *pipeline_targets12(p, kind),
                        .depth = depth ? depth->target.view : VK_NULL_HANDLE};
    Colors12 selected = {.count = r->count > 1 ? r->count : 0, .program = program};
    for (uint32_t i = 0; i < r->count; ++i) {
        Surface12 *s = i ? extra[i - 1] : target;
        if (!next.layout.formats[i])
            continue;
        if (s) {
            if (s->samples != r->samples) {
                if (new_failure12(p, "color-samples"))
                    fprintf(stderr, "compat vk12 rt=%u samples=%u of %u\n", i, s->samples, r->samples);
                return pipeline_failure12(p, "color-samples", VK_ERROR_INITIALIZATION_FAILED);
            }
            VkImageSubresourceRange range = rgba;
            range.layerCount = s->layers;
            int view = image_view12(g, s, r->formats[i], default_view12(s), range,
                                    VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &next.colors[i]);
            if (view) {
                if (new_failure12(p, "color-view"))
                    fprintf(stderr, "compat vk12 rt=%u resource=%u vk=%u usage=%x view=%u\n",
                        i, s->format12, s->format, s->usage, r->formats[i]);
                return pipeline_failure12(p, "color-view", view);
            }
            for (unsigned j = 0; j < i; ++j)
                if (selected.targets[j] == s)
                    return pipeline_failure12(p, "color-repeated", VK_ERROR_INITIALIZATION_FAILED);
            selected.targets[i] = s;
        } else {
            if (i || !g->current->image || r->samples != 1 || next.layout.formats[i] != g->target_format) {
                if (new_failure12(p, "swap"))
                    fprintf(stderr, "compat vk12 swap rt=%u image=%d expected=%u vk=%u actual_vk=%u\n",
                        i, !!g->current->image, r->formats[i], dxgi_format12(r->formats[i]), g->target_format);
                return pipeline_failure12(p, "swap", VK_ERROR_FORMAT_NOT_SUPPORTED);
            }
            int view = color_view(g, g->current->image, g->target_format, &g->current->view);
            if (view)
                return pipeline_failure12(p, "swap-view", view);
            next.colors[0] = g->current->view;
        }
    }
    if (depth && (depth->samples != r->samples || !depth->target.view)) {
        if (new_failure12(p, "depth-samples"))
            fprintf(stderr, "compat vk12 depth samples=%u of %u view=%d\n", depth->samples, r->samples,
                !!depth->target.view);
        return pipeline_failure12(p, "depth-samples", VK_ERROR_INITIALIZATION_FAILED);
    }
    struct Draw *d = g->draw;
    // A shader can read one plane while the tests write the other.
    const uint32_t z = depth ? written_depth12(r->depth, absent) : 0;
    const uint32_t ops = depth ? written_stencil12(r->stencil, absent) : 0;
    const int planes = (z & 16 ? 0 : 1) | (stencil_writes12(ops) ? 0 : 2);
    const Surface12 *owner = depth && depth->target.whole ? depth->target.whole : depth;
    const int read_only = depth && planes && (planes != 2 || stencil_format(depth->format)) &&
                          ((p->layout->resident && (owner->resident_planes & planes)) ||
                           depth_sampled12(p, items, count, depth, planes)) ? planes : 0;
    // Testing depth can continue the pass that sampled it without spilling
    // the color tiles. Only inherit that layout within the same pass.
    const int keep_read = depth && !read_only && planes == 3 && g->rendering && d->spirv12 &&
                          g->draw_depth12 == depth && g->depth_read12 == 3;
    if (read_only || keep_read)
        next.layout.depth_layout = sampled_layout12(keep_read ? planes : read_only);
    // An image that is bound but not attached can change the area alone.
    if (g->rendering && (!d->spirv12 || memcmp(&d->targets, &next, sizeof(next)) ||
                         d->area.extent.width != size.width || d->area.extent.height != size.height))
        end_draw(g);
    // A draw that writes from a shader cannot leave the wait for the end of the pass.
    if (g->wait_reads12 && p->layout->shader_writes)
        end_draw(g);
    const int writes = planes != 3;
    if (writes)
        write_depth(g);
    // The same goes for an image that the pass does not store.
    if (g->rendering && g->tiles.idle & p->touched) {
        break_promise12(&g->tiles, p->touched);
        end_draw(g);
    }
    if (!g->rendering)
        select_surface(g, target, depth);
    g->colors12 = selected;
    g->depth_read12 = keep_read ? planes : read_only;
    d->spirv12 = 1;
    d->restart12 = r->restart;
    d->fixed12 = 0;
    d->active->pass = pass_index(g, draw_format(g));
    activate_layout(g);
    // Preparing descriptors can end the pass. Bind sets on the command
    // buffer that will execute Draw, including a fresh MSAA secondary.
    VkDescriptorSet sets[SETS12] = {0};
    ++g->draw12;
    if (p->layout->resident || keep_indexed)
        g->blind12 = g->draw12;
    int rc = bind_set12(g, p, heaps, items, count, sets, keep_indexed);
    const char *phase = rc ? "descriptors" : "attachments";
    if (!rc && !g->rendering) {
        // Changing targets or preparing descriptors ended the previous pass.
        if (keep_read) {
            g->depth_read12 = 0;
            next.layout.depth_layout = pipeline_targets12(p, kind)->depth_layout;
            d->active->pass = pass_index(g, draw_format(g));
        }
        // A fully read-only attachment must leave this pass before either
        // plane can change, even when the command list gave no lookahead.
        g->tiles.depth_kept = !writes && (g->tiles.unwritten || (read_only == 3 && g->tiles.keep_depth));
        g->tiles.idle = ~(g->tiles.touched | p->touched);
        // The clears of a larger image reach further than this pass.
        if (uneven && first && !target && (g->extent.width != size.width || g->extent.height != size.height))
            flush_tile_target(g, g->current);
        for (uint32_t i = 0; uneven && i <= r->count; ++i) {
            Surface12 *s = i == r->count ? depth : selected.targets[i];
            if (s && (s->extent.width != size.width || s->extent.height != size.height))
                flush_tile_target(g, &s->target);
        }
        rc = start_tiles12(g, &next, size, pipeline_pass12(p, kind));
    }
    if (rc) {
        discard_slices12(g);
        if (!g->rendering)
            close_windows12(g);
        return pipeline_failure12(p, phase, rc);
    }
    if (p->layout->push_bytes)
        CHECK(push_roots12(g, p, items, count));
    if (p->layout->start_bytes)
        vkCmdPushConstants(g->cmd, p->layout->handle, p->layout->start_stages,
                           p->layout->start_base, p->layout->start_bytes, starts);
    if (skewed)
        push_skews12(g, p->layout, skews);
    if (slice != UINT32_MAX)
        vkCmdPushConstants(g->cmd, p->layout->handle, VK_SHADER_STAGE_FRAGMENT_BIT, 0, sizeof(slice), &slice);
    if (!p->layout->resident) {
        if (keep_indexed && (d->recorder.batch != g->batch || d->recorder.cmd != g->cmd))
            sets[1] = p->retained;
        if (sets[1])
            p->retained = sets[1];
    }
    g->resident_writes12 |= p->layout->resident_writes;
    bind_sets12(g, p->layout, VK_PIPELINE_BIND_POINT_GRAPHICS, sets);
    skip_pso12 = pso_digits12(p);
    return VK_SUCCESS;
}

static VkRenderPass active_pass12(const struct Draw *d) {
    const Job12 *job = (const Job12 *)d->active;
    return pipeline_pass12(job->owner, job->targets);
}

// Why a vertex view stops a draw, or that the draw reads past its end.
const char *black_vertex_error12(void) { return vertex_reason12 ? vertex_reason12 : "unknown"; }

static void vertex_note12(const Gpu *g, const char *reason, unsigned slot, const Stream *s, uint32_t stride,
                          uint32_t width, uint64_t reads, uint32_t limit) {
    const struct Draw *d = g->draw;
    const Pipeline12 *p = d && d->spirv12 && d->active ? ((const Job12 *)d->active)->owner : NULL;
    // Pipelines of DXBC have no digest, but their program is a number.
    const uint32_t program = !p && d && d->active ? d->active->program : 0;
    const uint32_t count = p ? count_failure12(p, reason, slot, 1) : count_reason12(program, reason, slot, 1);
    if (count != 1 && !doubled12(count))
        return;
    const GeometryBuffer *b = input_buffer((Gpu *)g, s->id, slot, s->offset);
    fprintf(stderr, "compat vk12 vertex view: %s count=%u digest=%02x%02x%02x%02x program=%u slot=%u offset=%u stride=%u of %u "
            "element=%u reads=%llu limit=%u size=%u heap=%s\n",
            reason, count, p ? p->digest[0] : 0, p ? p->digest[1] : 0, p ? p->digest[2] : 0, p ? p->digest[3] : 0,
            program, slot, s->offset, s->stride, stride, width, (unsigned long long)reads, limit, b ? b->size : 0,
            s->id == UINT32_MAX ? "default" : "upload");
}
