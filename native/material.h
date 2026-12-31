#pragma once

// D3D12 keeps an object for each image that a draw names, and a game that streams names tens of thousands.
enum { MAX_RESOURCES = 8192, MAX_OBJECTS = 1 << 18, MAX_BINDINGS = 64, SETS_PER_POOL = 16, RECYCLED_PER_KIND = 16 };
enum { SAMPLED_TEXTURE, CONSTANT_BUFFER, STAGING_BUFFER, DEPTH_STENCIL, SAMPLER_STATE, MIP_ALIAS, RAW_ALIAS,
       GEOMETRY_ALIAS11 };
#define COMPARISON11 (UINT32_MAX - 4)
#define CUBE_COMPARISON11 (UINT32_MAX - 5)
#define SCATTER12 (UINT32_MAX - 7)
#define FLOAT_BUFFER12 (UINT32_MAX - 6)
#define MSAA_BASE11 (UINT32_MAX - 16)

typedef struct {
    uint32_t kind, width, height, levels, format, layers, cube, storage, depth, attachment;
    uint32_t filter, address, anisotropy, samples;
    float bias, min, max;
} ResourceKey;

typedef struct {
    uint32_t mask, first, layers, binding;
} ViewRange;

typedef struct MipView {
    struct MipView *next;
    ViewRange range;
    VkFormat format;
    VkImageView handle;
} MipView;

typedef struct {
    uint32_t number, vectors, layers;
} Binding;

typedef struct PackedLayer11 {
    struct PackedLayer11 *previous;
    uint32_t base, length, refs;
    uint16_t count, slot;
    uint8_t data[];
} PackedLayer11;

enum { PACKED_SLOTS11 = 4096, PACKED_WAYS11 = 8 };

static int packable_block11(size_t block) {
    return block && block <= 16 && !(block & (block - 1));
}

typedef struct {
    ResourceKey key;
    MipView *views;
    Target *attachment;
    uint64_t serial;
    size_t bytes;
    VkImage image;
    VkDeviceMemory memory;
    VkImageView view;
    VkSampler sampler;
    HostBuffer uniform;
    union {
        uint64_t ring_batch;
        uint64_t acquired_frame11; // Image with storage but no commands yet.
    };
    uint64_t offset_serial;
    uint32_t uniform_offset, available, ring_used;
    uint32_t width, height, levels, block_bytes;
    VkFormat format;
    uint32_t source, next12, heap11, memory_type11;
    VkDeviceSize reusable11; // Physical allocation size, zero for dedicated or external images.
    union {
        ViewRange range;
        struct { uint32_t offset, bytes; } raw;
    };
    uint64_t referenced;
    uint32_t initialized;
    uint32_t host_next11; // Next initial upload plus one, or UINT32_MAX during a disjoint restore.
    uint64_t changed; // Told apart by touch11.
    int shadowed; // The current uniform slice is readable by seed11.h and faded11.h.
    int several; // The image may have views of several formats.
    VkImageLayout depth_layout;
    uint16_t uploaded[6];
    uint8_t host_transfer11; // The image was created with HOST_TRANSFER usage.
    uint16_t *arrays;
    struct Page *stage_page11; // Borrowed from the coherent pool, never a standalone buffer.
    PackedLayer11 *packed11;
    union {
        uint64_t examined11; // Content version already considered for eviction.
        uint64_t recycled11; // Frame returned to the cache, only in ResourceCache.
    };
    size_t pending_image11; // Charge on first use. Pending view aliases name the same source.
} Resource;

typedef struct Upload {
    HostBuffer staging;
    size_t cursor;
    uint64_t batch, frame;
    struct Upload *next;
} Upload;

typedef struct Descriptors {
    struct Descriptors *next;
    uint64_t serial, batch, sampled_depth11, rgba11;
    VkDescriptorSet set;
    uint32_t ids[MAX_BINDINGS];
} Descriptors;

typedef struct Pool {
    VkDescriptorPool handle;
    uint32_t used;
    struct Pool *next;
    uint64_t oldest;
    Descriptors entries[SETS_PER_POOL];
    VkDescriptorBufferInfo buffers12[];
} Pool;

typedef struct {
    Resource objects[RECYCLED_PER_KIND];
    uint32_t count, replace;
} ResourceCache;

typedef enum { DRAW11, DISPATCH11, DRAW12, DISPATCH12, DISPATCH_BUFFERS12, DISPATCH_LINEAR12 } LayoutKind;

typedef struct DescriptorLayout {
    struct DescriptorLayout *next;
    VkDescriptorSetLayout layout;
    VkPipelineLayout pipeline;
    LayoutKind kind;
    uint32_t slots, dynamic_count, pixel_store, fragment_resources, pixel_buffers;
    uint8_t dynamic_index[MAX_BINDINGS];
    uint8_t dynamic_slots[MAX_BINDINGS]; // By index.
    VkDescriptorSetLayoutBinding bindings[MAX_BINDINGS];
    uint32_t vectors[MAX_BINDINGS], layers[MAX_BINDINGS];
    Pool *pools;
    Descriptors *buckets[256];
} DescriptorLayout;

struct Material {
    Resource *objects, *retired;
    ResourceCache cache[MIP_ALIAS];
    uint64_t serial;
    uint32_t count, capacity, retired_count, retired_capacity;
    size_t bytes, limit;
    size_t request11;
    uint64_t host_goal11;
    VkDeviceSize required11;
    int budget_denied11;
    int oom_heap11;
    size_t reclaimed11;
    uint64_t reused_images11, reused_bytes11;
    uint64_t aged_cache11, aged_uploads11;
    uint64_t host_images11, host_bytes11, host_fallback11, host_restored11;
    uint64_t deferred_clears11, replayed_clears11, parked_clears11, parked_unused11;
    uint32_t unused_cursor11;
    uint32_t idle_candidates11[2][32]; // Weak IDs plus one for unused and cleared images.
    uint64_t evictions11, evicted_bytes11, restores11, stage_bytes11, packed_reads11, overwritten11;
    PackedLayer11 *packed_index11[PACKED_SLOTS11]; // Weak references, never retain an unused upload.
    size_t packed_shared11;
    const uint32_t *pins11; // Inputs of a multi-resource operation being restored together.
    uint32_t pin_count11;
    uint64_t host_batch11; // Storage writes through this batch are visible to the CPU.
    DescriptorLayout *layouts, *active;
    Descriptors *bound;
    Upload *uploads;
    VkBufferMemoryBarrier zero_blocks;
    uint64_t zero_batch;
    int dirty;
    // A constant that may be bound moved within its buffer, or got another one.
    int renamed11, replaced11;
    uint64_t settled11; // The batch that keeps `kept11` and all it names.
    const Descriptors *kept11;
    struct Uniforms12 *uniforms12;
    struct Raw12 *raw12;
    uint32_t offsets12[MAX_BINDINGS];
    uint32_t free12, samplers12[128], sampler_count12;
};

// Each immutable upload owns one reference to its predecessor. A collision
// can only replace an index entry. Sharing always requires full equality.
static uint32_t packed_bucket11(const PackedLayer11 *p) {
    uint32_t h = p->length ^ (p->base * 65537u) ^ (p->previous ? p->previous->length : 0);
    for (size_t i = 0; i < p->length; i += 1 + p->length / 8)
        h = (h ^ p->data[i]) * 16777619u;
    return (h ^ (h >> 16)) % (PACKED_SLOTS11 / PACKED_WAYS11) * PACKED_WAYS11;
}

static size_t free_packed11(struct Material *m, PackedLayer11 *p) {
    size_t released = 0;
    while (p) {
        if (--p->refs)
            break;
        // Do not fault in pages of cold pixel data just to free an upload.
        if (p->slot < PACKED_SLOTS11 && m->packed_index11[p->slot] == p)
            m->packed_index11[p->slot] = NULL;
        released += sizeof(*p) + p->length;
        PackedLayer11 *next = p->previous;
        free(p);
        p = next;
    }
    return released;
}

static void destroy_resource(Gpu *g, Resource *r) {
    ++g->draw_epoch;
    if (r->key.kind >= MIP_ALIAS)
        return;
    if (r->packed11) {
        size_t released = free_packed11(g->material, r->packed11);
        g->material->bytes -= released;
        g->material->packed_shared11 -= r->bytes - released;
        r->packed11 = NULL;
        return;
    }
    g->material->bytes -= r->bytes;
    free(r->arrays);
    if (g->depth_pairs && r->view && r->key.kind == DEPTH_STENCIL)
        discard_depth_pairs(g, r->view, VK_NULL_HANDLE);
    for (uint32_t mip = 0; r->attachment && mip < r->levels; ++mip) {
        Target *target = &r->attachment[mip];
        if (g->depth_pairs && target->view)
            discard_depth_pairs(g, target->view, target->alternate_view);
        else if (g->depth_pairs && target->alternate_view)
            discard_depth_pairs(g, target->alternate_view, VK_NULL_HANDLE);
        if (target->snorm_view11) {
            discard_depth_pairs(g, target->snorm_view11, VK_NULL_HANDLE);
            vkDestroyFramebuffer(g->device, target->snorm_fb11, NULL);
            expire12(g, (uint64_t)target->snorm_view11);
            vkDestroyImageView(g->device, target->snorm_view11, NULL);
        }
        vkDestroyFramebuffer(g->device, target->fb, NULL);
        vkDestroyFramebuffer(g->device, target->alternate_fb, NULL);
        expire12(g, (uint64_t)target->alternate_view);
        vkDestroyImageView(g->device, target->alternate_view, NULL);
        if (target->view != r->view) {
            expire12(g, (uint64_t)target->view);
            vkDestroyImageView(g->device, target->view, NULL);
        }
    }
    free(r->attachment);
    while (r->views) {
        MipView *v = r->views;
        r->views = v->next;
        if (r->key.kind == DEPTH_STENCIL)
            discard_depth_pairs(g, v->handle, VK_NULL_HANDLE);
        expire12(g, (uint64_t)v->handle);
        vkDestroyImageView(g->device, v->handle, NULL);
        free(v);
    }
    expire12(g, (uint64_t)r->sampler);
    if (r->sampler)
        vkDestroySampler(g->device, r->sampler, NULL);
    expire12(g, (uint64_t)r->view);
    if (r->view)
        vkDestroyImageView(g->device, r->view, NULL);
    if (r->image)
        vkDestroyImage(g->device, r->image, NULL);
    if (r->memory)
        free_device_memory(g, r->memory);
    if (r->uniform.buffer && !r->stage_page11)
        free_host_buffer(g, &r->uniform);
}

// A creation that fails leaves its number free. The program can go on and ask for another object.
static int settle11(Gpu *g, Resource *r, int rc) {
    if (rc != VK_SUCCESS) {
        destroy_resource(g, r);
        *r = (Resource){0};
    }
    return rc;
}

static void recycle_resource(Gpu *g, const Resource *r) {
    ResourceCache *pool = &g->material->cache[r->key.kind];
    uint32_t slot;
    if (pool->count < RECYCLED_PER_KIND)
        slot = pool->count++;
    else {
        slot = pool->replace++ % RECYCLED_PER_KIND;
        destroy_resource(g, &pool->objects[slot]);
    }
    pool->objects[slot] = *r;
    pool->objects[slot].recycled11 = g->frames;
}

static void collect_material(Gpu *g) {
    struct Material *m = g->material;
    for (uint32_t i = 0; i < m->retired_count; ++i)
        recycle_resource(g, &m->retired[i]);
    m->retired_count = 0;
}

int black_gpu_prior12(Gpu *g, int wait);
static int held_material11(const Gpu *g);
static int releases_after_flush11(const Gpu *g);
static int retire_resource(Gpu *g, const Resource *r);

static int retry_material11(const Gpu *g, int rc) {
    return (rc == VK_ERROR_OUT_OF_DEVICE_MEMORY || rc == VK_ERROR_OUT_OF_HOST_MEMORY ||
            rc == VK_ERROR_TOO_MANY_OBJECTS || rc == VK_ERROR_MEMORY_MAP_FAILED) && held_material11(g);
}

static void release_stage_page11(Gpu *g, Resource *r);

int black_gpu_material_release(Gpu *g, uint32_t id) {
    struct Material *m = g->material;
    if (!m || id >= m->count || !m->objects[id].serial)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = &m->objects[id];
    if (id == g->depth_id11) {
        end_draw(g);
        g->depth_id11 = UINT32_MAX;
    }
    int bound = id == g->target_id11;
    for (unsigned i = 0; i < g->colors11.count; ++i)
        bound |= g->colors11.ids[i] == id;
    if (bound) {
        g->colors11.count = 0;
        end_draw(g);
        g->target_id11 = UINT32_MAX;
        g->target_mip11 = 0;
        g->format11 = VK_FORMAT_UNDEFINED;
    }
    // A subrange view is owned by its source image or buffer, including during GPU retirement.
    if (r->stage_page11) {
        // The pool retains the slice until the last transfer finishes.
        release_stage_page11(g, r);
        destroy_resource(g, r);
    } else if (r->packed11 || r->pending_image11) {
        destroy_resource(g, r);
    } else if (r->key.kind < MIP_ALIAS) {
        if (in_flight(g, r->referenced)) {
            CHECK(retire_resource(g, r));
        } else {
            recycle_resource(g, r);
        }
    }
    *r = (Resource){0};
    return VK_SUCCESS;
}

static uint64_t material_budget11(const AdapterInfo *info) {
    return info->dedicated ? info->dedicated / 4 : info->shared / 8;
}

static int idle_image11(const Gpu *g, uint32_t id);
static void trace_placed11(const Gpu *g);

// Sample the live set at budget changes and infrequently during play, only
// with memory tracing enabled. Pending images are uncharged logical bytes.
static void trace_images11(const Gpu *g) {
    const struct Material *m = g->material;
    size_t sampled = 0, targets = 0, storage = 0, depth = 0, packed = 0, pending = 0, staging = 0;
    size_t unused = 0, recent = 0, idle = 0, candidates = 0, pending_depth = 0;
    uint32_t packed_count = 0, pending_count = 0, aliases = 0;
    for (uint32_t i = 0; i < m->count; ++i) {
        const Resource *r = &m->objects[i];
        if (!r->serial)
            continue;
        if (r->key.kind == MIP_ALIAS)
            aliases += r->pending_image11 != 0;
        else if (r->key.kind == DEPTH_STENCIL) {
            depth += r->bytes;
            if (!r->memory)
                pending_depth += r->pending_image11;
        } else if (r->key.kind == STAGING_BUFFER)
            staging += r->bytes;
        else if (r->key.kind == SAMPLED_TEXTURE) {
            if (r->packed11) {
                packed += r->bytes;
                ++packed_count;
            } else if (r->pending_image11 && !r->bytes) {
                pending += r->pending_image11;
                ++pending_count;
            } else if (r->key.attachment) {
                targets += r->bytes;
                if (!r->referenced)
                    unused += r->bytes;
                else if (r->referenced >= g->batch || g->batch - r->referenced < 8)
                    recent += r->bytes;
                else {
                    idle += r->bytes;
                    if (idle_image11(g, i))
                        candidates += r->bytes;
                }
            } else if (r->key.storage)
                storage += r->bytes;
            else
                sampled += r->bytes;
        }
    }
    fprintf(stderr, "compat live_images sampled=%zu targets=%zu storage=%zu depth=%zu staging=%zu"
                    " packed=%zu/%u unbound=%zu/%u pending_views=%u reused=%" PRIu64 "/%" PRIu64
                    " saved=%" PRIu64 " evicted=%" PRIu64 " restored=%" PRIu64
                    " stage_upload=%" PRIu64 " packed_shared=%zu packed_reads=%" PRIu64
                    " overwritten=%" PRIu64 "\n",
            sampled, targets, storage, depth, staging, packed, packed_count, pending, pending_count, aliases,
            m->reused_bytes11, m->reused_images11, m->evicted_bytes11, m->evictions11, m->restores11,
            m->stage_bytes11, m->packed_shared11, m->packed_reads11, m->overwritten11);
    fprintf(stderr, "compat targets11 frame=%" PRIu64 " batch=%" PRIu64 " bytes=%zu limit=%zu"
                    " unused=%zu recent=%zu older=%zu candidates=%zu"
                    " deferred_clears=%" PRIu64 " replayed_clears=%" PRIu64 " parked_clears=%" PRIu64
                    " parked_unused=%" PRIu64 " unbound_depth=%zu\n",
            (uint64_t)g->frames, (uint64_t)g->batch, m->bytes, m->limit, unused, recent, idle, candidates,
            m->deferred_clears11, m->replayed_clears11, m->parked_clears11, m->parked_unused11, pending_depth);
    size_t uploads = 0, free_uploads = 0, cached = 0;
    for (const Upload *u = m->uploads; u; u = u->next) {
        uploads += u->staging.size;
        if (!in_flight(g, u->batch))
            free_uploads += u->staging.size;
    }
    for (unsigned i = 0; i < SAMPLER_STATE; ++i)
        for (uint32_t j = 0; j < m->cache[i].count; ++j)
            cached += m->cache[i].objects[j].bytes;
    fprintf(stderr, "compat pools11 uploads=%zu idle_uploads=%zu cached=%zu"
                    " aged_uploads=%" PRIu64 " aged_cache=%" PRIu64
                    " host_images=%" PRIu64 " host_bytes=%" PRIu64 " host_fallback=%" PRIu64
                    " host_restored=%" PRIu64 "\n",
            uploads, free_uploads, cached, m->aged_uploads11, m->aged_cache11,
            m->host_images11, m->host_bytes11, m->host_fallback11, m->host_restored11);
    trace_placed11(g);
}

// The initial budget only makes stale upload pages and cached objects go first. Windows keeps
// serving allocations until memory runs out, so grow while the host still has room to spare.
static int grow_material(Gpu *g, size_t bytes) {
    struct Material *m = g->material;
    const AdapterInfo *info = &g->adapter->info;
    if (ledger_on())
        trace_images11(g);
    const uint64_t step = 128u << 20;
    uint64_t total, available;
    black_host_memory(&total, &available);
    uint64_t cap = (info->dedicated ? info->dedicated : info->shared) / 2;
    if (cap > total / 2)
        cap = total / 2;
    uint64_t needed = m->bytes + bytes;
    uint64_t next = (needed + step - 1) / step * step;
    if (next > cap)
        next = cap;
    // The step amortizes host queries. Its unused tail is optional, unlike
    // the host reserve and both physical caps.
    const uint64_t reserve = HOST_RESERVE;
    if (next < needed)
        return 0;
    if (available < reserve + bytes) {
        if (available)
            m->host_goal11 = reserve + (next - m->bytes);
        return 0;
    }
    if (next - m->bytes > available - reserve)
        next = m->bytes + (available - reserve);
    fprintf(stderr, "compat material growth used=%zu limit=%zu next=%" PRIu64 " available=%" PRIu64
                    "\n", m->bytes, m->limit, next, available);
    m->limit = (size_t)next;
    return 1;
}

static void free_upload11(Gpu *g, Upload **link) {
    Upload *u = *link;
    *link = u->next;
    g->material->bytes -= u->staging.size;
    free_host_buffer(g, &u->staging);
    free(u);
}

// Use presented frames, not batch numbers. A loading screen can submit
// hundreds of transfers between presents. Release one large idle block
// at a time, without a fence wait or a host-memory query.
enum { IDLE_FRAMES11 = 240, IDLE_BLOCK11 = 1 << 20 };

static void age_uploads11(Gpu *g) {
    for (Upload **link = &g->material->uploads; *link; link = &(*link)->next) {
        Upload *u = *link;
        if (u->staging.size >= IDLE_BLOCK11 && g->frames - u->frame >= IDLE_FRAMES11 &&
            !in_flight(g, u->batch)) {
            g->material->aged_uploads11 += u->staging.size;
            free_upload11(g, link);
            return;
        }
    }
}

static void age_cache11(Gpu *g) {
    for (unsigned i = 0; i < SAMPLER_STATE; ++i) {
        ResourceCache *pool = &g->material->cache[i];
        for (uint32_t j = 0; j < pool->count; ++j) {
            Resource *r = &pool->objects[j];
            if (r->bytes >= IDLE_BLOCK11 && g->frames - r->recycled11 >= IDLE_FRAMES11) {
                g->material->aged_cache11 += r->bytes;
                destroy_resource(g, r);
                *r = pool->objects[--pool->count];
                return;
            }
        }
    }
}

static int reserve_bytes(Gpu *g, size_t bytes) {
    struct Material *m = g->material;
    m->host_goal11 = 0;
    if (bytes > (256u << 20))
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    const size_t limit = bytes <= m->limit ? m->limit - bytes : 0;
    // Give the caller a chance to reuse a submitted D3D11 resource before
    // evicting cached objects or growing the budget for a second version.
    if (m->bytes > limit && held_material11(g))
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    // Uploads from older batches are reusable only after their fence has completed.
    for (Upload **link = &m->uploads; *link && m->bytes > limit;) {
        Upload *u = *link;
        if (u->cursor && in_flight(g, u->batch)) {
            link = &u->next;
            continue;
        }
        free_upload11(g, link);
    }
    for (unsigned i = 0; i < SAMPLER_STATE && m->bytes > limit; i++) {
        ResourceCache *pool = &m->cache[i];
        while (pool->count && m->bytes > limit)
            destroy_resource(g, &pool->objects[--pool->count]);
    }
    if ((m->bytes > limit || bytes > m->limit) && !grow_material(g, bytes)) {
        fprintf(stderr, "compat material budget used=%zu request=%zu limit=%zu retired=%u\n",
                m->bytes, bytes, m->limit, m->retired_count);
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    }
    m->bytes += bytes;
    return VK_SUCCESS;
}

// After fence reuse, pool trimming and any affordable smaller transfers,
// try the host only when its reserve was the last obstacle. If only one
// band fits after recovery, let pixels11 split it without double charging.
static int retry_reservation11(Gpu *g, int rc, size_t bytes, size_t minimum) {
    struct Material *m = g->material;
    if (rc != VK_ERROR_OUT_OF_DEVICE_MEMORY || !m->host_goal11 ||
        !recover_memory(g, rc, minimum, m->host_goal11))
        return rc;
    rc = reserve_bytes(g, bytes);
    if (rc != VK_SUCCESS && minimum < bytes)
        grow_material(g, minimum);
    return rc;
}

static int material_pressure11(const Gpu *g, char *out, size_t capacity) {
    const struct Material *m = g->material;
    if (!m)
        return 0;
    size_t retired = 0, uploads = 0, cached = 0;
    uint32_t live = 0;
    for (uint32_t i = 0; i < m->count; ++i)
        live += m->objects[i].serial != 0;
    for (uint32_t i = 0; i < m->retired_count; ++i)
        retired += m->retired[i].bytes;
    for (const Upload *u = m->uploads; u; u = u->next)
        uploads += u->staging.size;
    for (unsigned i = 0; i < SAMPLER_STATE; ++i)
        for (uint32_t j = 0; j < m->cache[i].count; ++j)
            cached += m->cache[i].objects[j].bytes;
    int oversize = m->request11 > (256u << 20);
    const char *reason = !m->budget_denied11 ? "driver" : oversize ? "object-limit" : "budget";
    snprintf(out, capacity,
             "cause=%s used=%zu request=%zu limit=%zu required=%" PRIu64
             " live=%u retired=%u retired_bytes=%zu uploads=%zu cached=%zu recording=%d pending=%d"
             " image_oom_heap=%d reclaimed=%zu",
             reason, m->bytes, m->request11, m->limit, m->required11, live, m->retired_count,
             retired, uploads, cached, g->recording, g->pending, m->oom_heap11, m->reclaimed11);
    // After a budget denial only the current batch can still own upload pages.
    return m->budget_denied11 && !oversize && g->recording && !g->pending &&
           g->current && m->request11 <= m->limit && m->bytes > m->limit - m->request11 &&
           retired + uploads >= m->bytes - (m->limit - m->request11);
}

int black_gpu_material_pressure11(const Gpu *g, char *out, size_t capacity) {
    // The display receiver uses the regular window flush.
    return material_pressure11(g, out, capacity) && g->current->layout != VK_IMAGE_LAYOUT_GENERAL;
}

int black_gpu_submit12(Gpu *g, int target);
int black_gpu_submit(Gpu *g);
int black_gpu_complete(Gpu *g, int wait);

// Only retry at operation boundaries, before recording barriers or holding
// upload pointers. A present-style resume can append to the very same batch,
// so wait for the fence here before reusing any pages.
static int drain_budget11(Gpu *g, int *drained) {
    char detail[384];
    if (!material_pressure11(g, detail, sizeof(detail)))
        return VK_SUCCESS;
    // An exported image stays foreign until the first operation that
    // acquires it. A batch of private uploads must leave its release fence
    // for that operation. GENERAL alone does not imply foreign ownership.
    int target = 1;
#ifdef BLACK_DISPLAY
    target = !g->current->foreign;
#endif
    fprintf(stderr, "compat material drain target=%d %s frame=%" PRIu64 "\n", target, detail, g->frames);
    CHECK(black_gpu_submit12(g, target));
    CHECK(black_gpu_complete(g, 1));
    *drained = 1;
    return VK_SUCCESS;
}

static void free_material(Gpu *g) {
    struct Material *m = g->material;
    if (!m)
        return;
    while (m->layouts) {
        DescriptorLayout *set = m->layouts;
        m->layouts = set->next;
        while (set->pools) {
            Pool *p = set->pools;
            set->pools = p->next;
            vkDestroyDescriptorPool(g->device, p->handle, NULL);
            free(p);
        }
        vkDestroyPipelineLayout(g->device, set->pipeline, NULL);
        vkDestroyDescriptorSetLayout(g->device, set->layout, NULL);
        free(set);
    }
    while (m->uploads)
        free_upload11(g, &m->uploads);
    for (uint32_t i = 0; i < m->count; ++i)
        destroy_resource(g, &m->objects[i]);
    for (uint32_t i = 0; i < m->retired_count; ++i)
        destroy_resource(g, &m->retired[i]);
    for (unsigned i = 0; i < MIP_ALIAS; ++i)
        for (uint32_t j = 0; j < m->cache[i].count; ++j)
            destroy_resource(g, &m->cache[i].objects[j]);
    free(m->uniforms12);
    free(m->raw12);
    free(m->objects);
    free(m->retired);
    free(m);
}

static int material(Gpu *g) {
    if (g->material)
        return VK_SUCCESS;
    g->material = calloc(1, sizeof(struct Material));
    if (!g->material)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    uint64_t budget = material_budget11(&g->adapter->info);
    if (budget < (256u << 20))
        budget = 256u << 20;
    if (budget > (1u << 30))
        budget = 1u << 30;
    g->material->limit = (size_t)budget;
    return VK_SUCCESS;
}

static int relieve_images11(Gpu *g, size_t deficit, uint32_t keep);
static int release_simple_images11(Gpu *g, size_t goal, uint32_t keep);
static int reuse_idle11(Gpu *g, VkDeviceSize size, uint32_t type, VkDeviceMemory *out);

static void offer_idle11(struct Material *m, const Resource *r, unsigned clear) {
    if (r->key.kind == SAMPLED_TEXTURE && r->reusable11 >= IDLE_BLOCK11 && (r->key.attachment || r->key.storage) &&
        !r->key.depth && r->key.layers == 1) {
        size_t slots = sizeof(m->idle_candidates11[0]) / sizeof(uint32_t);
        m->idle_candidates11[clear][r->source % slots] = r->source + 1;
    }
}

// VK_NOT_READY means a fence retired work. Recheck the pool and budget.
static int charge_resource11(Gpu *g, ResourceKey key, size_t bytes, int *drained) {
    struct Material *m = g->material;
    m->request11 = bytes;
    m->required11 = 0;
    m->oom_heap11 = -1;
    m->reclaimed11 = 0;
    int rc = reserve_bytes(g, bytes);
    if (bytes <= (256u << 20) && retry_material11(g, rc)) {
        CHECK(black_gpu_prior12(g, 1));
        return VK_NOT_READY;
    }
    m->budget_denied11 = rc == VK_ERROR_OUT_OF_DEVICE_MEMORY;
    // Structured buffers are prepared before binding the draw or dispatch.
    // No command in progress holds a slice of the new buffer.
    if (m->budget_denied11 &&
        (key.kind == SAMPLED_TEXTURE || key.kind == DEPTH_STENCIL || key.kind == STAGING_BUFFER ||
         (key.kind == CONSTANT_BUFFER && key.storage))) {
        if (!*drained) {
            CHECK(drain_budget11(g, drained));
            if (*drained)
                return VK_NOT_READY;
        }
        if (bytes && bytes <= (256u << 20) && m->bytes >= (512u << 20)) {
            size_t before = m->bytes;
            CHECK(relieve_images11(g, m->bytes + bytes - m->limit, UINT32_MAX));
            if (m->bytes < before)
                rc = reserve_bytes(g, bytes);
        }
    }
    rc = retry_reservation11(g, rc, bytes, bytes);
    m->budget_denied11 = rc == VK_ERROR_OUT_OF_DEVICE_MEMORY;
    return rc;
}

static int resource(Gpu *g, uint32_t id, ResourceKey key, size_t bytes, Resource **out) {
    CHECK(material(g));
    struct Material *m = g->material;
    if (id > m->count || id >= MAX_OBJECTS || (id < m->count && m->objects[id].serial))
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (id == m->capacity) {
        uint32_t capacity = m->capacity ? m->capacity * 2 : 32;
        Resource *objects = realloc(m->objects, capacity * sizeof(*objects));
        if (!objects)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        m->objects = objects;
        m->capacity = capacity;
    }
    if (id == m->count)
        ++m->count;
    int drained = 0;
    Resource *r = *out = &m->objects[id];
    *r = (Resource){0};
retry:
    if (key.kind < MIP_ALIAS) {
        ResourceCache *pool = &m->cache[key.kind];
        for (uint32_t i = pool->count; i-- > 0;) {
            if (memcmp(&pool->objects[i].key, &key, sizeof(key)))
                continue;
            *r = pool->objects[i];
            pool->objects[i] = pool->objects[--pool->count];
            r->initialized = 0;
            r->host_next11 = 0;
            r->shadowed = 0;
            r->depth_layout = VK_IMAGE_LAYOUT_UNDEFINED;
            if (r->arrays)
                memset(r->arrays, 0, (key.layers + key.levels) * sizeof(*r->arrays));
            else
                memset(r->uploaded, 0, sizeof(r->uploaded));
            r->referenced = r->examined11 = 0;
            if (r->attachment)
                r->attachment->plain11 = 0;
            r->uniform_offset = r->available = r->ring_used = 0;
            r->ring_batch = r->offset_serial = 0;
            if (key.kind == SAMPLED_TEXTURE)
                r->acquired_frame11 = g->frames;
            r->source = id;
            r->serial = ++m->serial;
            offer_idle11(m, r, 0);
            return VK_SUCCESS;
        }
        // A driver allocation can fail below our byte limit. Before creating
        // a new object, recover any objects still queued by this frame's Flush.
        if (releases_after_flush11(g)) {
            CHECK(black_gpu_prior12(g, 1));
            goto retry;
        }
    }
    int rc = charge_resource11(g, key, bytes, &drained);
    if (rc == VK_NOT_READY)
        goto retry;
    if (rc != VK_SUCCESS)
        return rc;
    r->key = key;
    r->bytes = bytes;
    r->serial = ++m->serial;
    return VK_SUCCESS;
}

typedef struct {
    uint32_t bytes, dim;
} TexelBlock;

typedef struct {
    VkFormat vk;
    TexelBlock block;
} SampleFormat;

static const SampleFormat sample_formats[] = {
    [2] = {VK_FORMAT_R32G32B32A32_SFLOAT, {16, 1}},
    [3] = {VK_FORMAT_R32G32B32A32_UINT, {16, 1}},
    [4] = {VK_FORMAT_R32G32B32A32_SINT, {16, 1}},
    [10] = {VK_FORMAT_R16G16B16A16_SFLOAT, {8, 1}},
    [11] = {VK_FORMAT_R16G16B16A16_UNORM, {8, 1}},
    [12] = {VK_FORMAT_R16G16B16A16_UINT, {8, 1}},
    [13] = {VK_FORMAT_R16G16B16A16_SNORM, {8, 1}},
    [14] = {VK_FORMAT_R16G16B16A16_SINT, {8, 1}},
    [16] = {VK_FORMAT_R32G32_SFLOAT, {8, 1}},
    [17] = {VK_FORMAT_R32G32_UINT, {8, 1}},
    [18] = {VK_FORMAT_R32G32_SINT, {8, 1}},
    [24] = {VK_FORMAT_A2B10G10R10_UNORM_PACK32, {4, 1}},
    [25] = {VK_FORMAT_A2B10G10R10_UINT_PACK32, {4, 1}},
    [26] = {VK_FORMAT_B10G11R11_UFLOAT_PACK32, {4, 1}},
    [28] = {VK_FORMAT_R8G8B8A8_UNORM, {4, 1}},
    [29] = {VK_FORMAT_R8G8B8A8_SRGB, {4, 1}},
    [30] = {VK_FORMAT_R8G8B8A8_UINT, {4, 1}},
    [31] = {VK_FORMAT_R8G8B8A8_SNORM, {4, 1}},
    [32] = {VK_FORMAT_R8G8B8A8_SINT, {4, 1}},
    [34] = {VK_FORMAT_R16G16_SFLOAT, {4, 1}},
    [35] = {VK_FORMAT_R16G16_UNORM, {4, 1}},
    [36] = {VK_FORMAT_R16G16_UINT, {4, 1}},
    [37] = {VK_FORMAT_R16G16_SNORM, {4, 1}},
    [38] = {VK_FORMAT_R16G16_SINT, {4, 1}},
    [41] = {VK_FORMAT_R32_SFLOAT, {4, 1}},
    [42] = {VK_FORMAT_R32_UINT, {4, 1}},
    [43] = {VK_FORMAT_R32_SINT, {4, 1}},
    [49] = {VK_FORMAT_R8G8_UNORM, {2, 1}},
    [50] = {VK_FORMAT_R8G8_UINT, {2, 1}},
    [51] = {VK_FORMAT_R8G8_SNORM, {2, 1}},
    [52] = {VK_FORMAT_R8G8_SINT, {2, 1}},
    [54] = {VK_FORMAT_R16_SFLOAT, {2, 1}},
    [56] = {VK_FORMAT_R16_UNORM, {2, 1}},
    [57] = {VK_FORMAT_R16_UINT, {2, 1}},
    [58] = {VK_FORMAT_R16_SNORM, {2, 1}},
    [59] = {VK_FORMAT_R16_SINT, {2, 1}},
    [61] = {VK_FORMAT_R8_UNORM, {1, 1}},
    [62] = {VK_FORMAT_R8_UINT, {1, 1}},
    [63] = {VK_FORMAT_R8_SNORM, {1, 1}},
    [64] = {VK_FORMAT_R8_SINT, {1, 1}},
    [71] = {VK_FORMAT_BC1_RGBA_UNORM_BLOCK, {8, 4}},
    [72] = {VK_FORMAT_BC1_RGBA_SRGB_BLOCK, {8, 4}},
    [74] = {VK_FORMAT_BC2_UNORM_BLOCK, {16, 4}},
    [75] = {VK_FORMAT_BC2_SRGB_BLOCK, {16, 4}},
    [77] = {VK_FORMAT_BC3_UNORM_BLOCK, {16, 4}},
    [78] = {VK_FORMAT_BC3_SRGB_BLOCK, {16, 4}},
    [80] = {VK_FORMAT_BC4_UNORM_BLOCK, {8, 4}},
    [81] = {VK_FORMAT_BC4_SNORM_BLOCK, {8, 4}},
    [83] = {VK_FORMAT_BC5_UNORM_BLOCK, {16, 4}},
    [84] = {VK_FORMAT_BC5_SNORM_BLOCK, {16, 4}},
    [87] = {VK_FORMAT_B8G8R8A8_UNORM, {4, 1}},
    [91] = {VK_FORMAT_B8G8R8A8_SRGB, {4, 1}},
    [95] = {VK_FORMAT_BC6H_UFLOAT_BLOCK, {16, 4}},
    [96] = {VK_FORMAT_BC6H_SFLOAT_BLOCK, {16, 4}},
    [98] = {VK_FORMAT_BC7_UNORM_BLOCK, {16, 4}},
    [99] = {VK_FORMAT_BC7_SRGB_BLOCK, {16, 4}},
};

_Static_assert(sizeof(sample_formats) / sizeof(*sample_formats) <= sizeof(((Gpu *)0)->sample_support),
               "D3D11 format cache capacity");

// No sampler filters these. They serve D3D12 storage views, copies, and D3D11 textures that shaders load and store.
static int integer11(uint32_t format) {
    switch (format) {
    case 3: case 4: case 12: case 14: case 17: case 18: case 25: case 30: case 32: case 36:
    case 38: case 42: case 43: case 50: case 52: case 57: case 59: case 62: case 64:
        return 1;
    default:
        return 0;
    }
}

// robustImageAccess2 fills missing alpha with one. Only a view with four
// components can supply the all-zero result of an out-of-bounds D3D11 Load.
static int rgba_view11(VkFormat format) {
    return (format >= VK_FORMAT_R8G8B8A8_UNORM && format <= VK_FORMAT_R8G8B8A8_SRGB) ||
           (format >= VK_FORMAT_B8G8R8A8_UNORM && format <= VK_FORMAT_B8G8R8A8_SRGB) ||
           (format >= VK_FORMAT_R16G16B16A16_UNORM && format <= VK_FORMAT_R16G16B16A16_SFLOAT) ||
           (format >= VK_FORMAT_R32G32B32A32_UINT && format <= VK_FORMAT_R32G32B32A32_SFLOAT) ||
           format == VK_FORMAT_A2B10G10R10_UNORM_PACK32 || format == VK_FORMAT_A2B10G10R10_UINT_PACK32;
}

static TexelBlock texel_layout11(Gpu *g, uint32_t format, VkFormatFeatureFlags needed) {
    if (format >= sizeof(sample_formats) / sizeof(*sample_formats))
        return (TexelBlock){0};
    const SampleFormat *sample = &sample_formats[format];
    if (!sample->block.bytes || (sample->block.dim > 1 && !g->adapter->bc))
        return (TexelBlock){0};
    if (!g->sample_support[format]) {
        VkFormatProperties props;
        black_format_properties(g->physical, sample->vk, &props);
        g->sample_support[format] = (props.optimalTilingFeatures & needed) == needed ? 1 : 2;
    }
    return g->sample_support[format] == 1 ? sample->block : (TexelBlock){0};
}

TexelBlock black_gpu_sample_layout(Gpu *g, uint32_t format) {
    if (integer11(format))
        return (TexelBlock){0};
    return texel_layout11(g, format, VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT |
                                     VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT);
}

// The same for a D3D11 texture that a program may only load from.
TexelBlock black_gpu_load_layout11(Gpu *g, uint32_t format) {
    return integer11(format) ? texel_layout11(g, format, VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT)
                             : black_gpu_sample_layout(g, format);
}

enum { TARGET11 = 1, BLEND11 = 2 };

static uint32_t color_caps11(Gpu *g, uint32_t format) {
    if (!(format == 42 ? black_gpu_load_layout11(g, format) : black_gpu_sample_layout(g, format)).bytes ||
        color_index(sample_formats[format].vk) == COLOR_FORMATS ||
        (format == 10 && !g->adapter->rgba16_extent11.width))
        return 0;
    if (!g->color_support[format]) {
        VkFormatProperties props;
        black_format_properties(g->physical, sample_formats[format].vk, &props);
        const VkFormatFeatureFlags target = VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT |
            VK_FORMAT_FEATURE_TRANSFER_SRC_BIT | VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
        uint8_t caps = 4;
        if ((props.optimalTilingFeatures & target) == target)
            caps |= TARGET11 |
                (props.optimalTilingFeatures & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT ? BLEND11 : 0);
        g->color_support[format] = caps;
    }
    return g->color_support[format] & (TARGET11 | BLEND11);
}

// The renderable members of a typeless family. An image lists only
// these views, so the driver can keep it compressed.
static uint32_t color_members11(uint32_t format, uint32_t out[3]) {
    static const uint8_t families[][4] = {
        {1, 2}, {9, 10, 11}, {15, 16}, {23, 24}, {27, 28, 29, 31}, {33, 34, 35},
        {39, 41, 42}, {48, 49}, {53, 54, 56}, {60, 61}, {90, 87, 91}};
    for (unsigned i = 0; i < sizeof(families) / sizeof(*families); ++i) {
        if (families[i][0] != format)
            continue;
        out[0] = families[i][1];
        out[1] = families[i][2];
        out[2] = families[i][3];
        return out[2] ? 3 : out[1] ? 2 : 1;
    }
    out[0] = format;
    out[1] = 0;
    return 1;
}

// Every typed view of a family, for a texture that shaders write.
static uint32_t storage_members11(uint32_t base, uint32_t out[5]) {
    static const uint8_t families[][6] = {
        {1, 2, 3, 4}, {9, 10, 11, 12, 13, 14}, {15, 16, 17, 18}, {23, 24, 25}, {27, 28, 29, 30, 31, 32},
        {33, 34, 35, 36, 37, 38}, {39, 41, 42, 43}, {48, 49, 50, 51, 52}, {53, 54, 56, 57, 58, 59},
        {60, 61, 62, 63, 64}, {90, 87, 91}};
    out[0] = base;
    for (unsigned i = 0; i < sizeof(families) / sizeof(*families); ++i) {
        if (families[i][0] != base)
            continue;
        uint32_t count = 0;
        while (count < 5 && families[i][count + 1]) {
            out[count] = families[i][count + 1];
            ++count;
        }
        return count;
    }
    return 1;
}

static uint32_t mip_size(uint32_t n, uint32_t mip) { return n >> mip ? n >> mip : 1; }
static uint32_t blocks(uint32_t n, uint32_t dim) { return dim == 1 ? n : (n + 3) / 4; }

enum { VIEW_DEPTH_FACE = 3, VIEW_2D = 4, VIEW_ARRAY = 5, VIEW_3D = 8, VIEW_CUBE = 9, VIEW_CUBE_ARRAY = 10 };

uint32_t black_gpu_cube_array11(const Gpu *g) {
    return g && g->adapter->cube_array;
}

static uint32_t uploaded_mask(const Resource *r, uint32_t layer) {
    return r->arrays ? r->arrays[layer] : r->uploaded[layer];
}

static int texture_view_ready(const struct Material *m, const Resource *r, uint32_t expected) {
    uint32_t samples = expected - MSAA_BASE11;
    if (samples == 2 || samples == 4 || samples == 8)
        expected = 1;
    else
        samples = 1;
    if (expected == COMPARISON11 || expected == CUBE_COMPARISON11) {
        if (r->key.kind != MIP_ALIAS || m->objects[r->source].key.kind != DEPTH_STENCIL)
            return 0;
        expected = expected == CUBE_COMPARISON11 ? 6 : 1;
    }
    if (!r->view || r->range.binding != expected)
        return 0;
    const Resource *image = &m->objects[r->source];
    if (image->key.kind == DEPTH_STENCIL)
        return samples == image->key.samples && r->key.kind == MIP_ALIAS && r->format == image->format &&
               image->key.attachment == 0x48 && image->serial <= r->serial;
    if (samples != 1)
        return 0;
    uint32_t mask = r->range.mask;
    if ((image->initialized & mask) == mask)
        return 1;
    if (r->range.layers == image->key.layers)
        return 0;
    for (uint32_t i = r->range.first; i < r->range.first + r->range.layers; ++i)
        if ((uploaded_mask(image, i) & mask) != mask)
            return 0;
    return 1;
}

static int storage_view(const struct Material *m, const Resource *r, uint32_t expected) {
    uint32_t mask = r->range.mask;
    return r->view && r->range.binding == expected && mask && !(mask & (mask - 1)) &&
           m->objects[r->source].key.storage && m->objects[r->source].serial <= r->serial;
}

// A view of a written image in another format keeps only the uses that this format has.
static VkImageViewUsageCreateInfo view_usage11(Gpu *g, VkFormat format, int attachment) {
    VkFormatProperties props;
    black_format_properties(g->physical, format, &props);
    VkFormatFeatureFlags has = props.optimalTilingFeatures;
    return (VkImageViewUsageCreateInfo){
        .sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO,
        .usage = VK_IMAGE_USAGE_SAMPLED_BIT |
                 (has & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT ? VK_IMAGE_USAGE_STORAGE_BIT : 0) |
                 (attachment && (has & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT)
                      ? VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT : 0)};
}

static int texture_view_as(Gpu *g, Resource *r, uint32_t src, uint32_t base, uint32_t count,
                           uint32_t first, uint32_t layers, uint32_t dimension, VkFormat format) {
    Resource *texture = &g->material->objects[src];
    VkImageViewType type;
    uint32_t binding;
    switch (dimension) {
    case VIEW_DEPTH_FACE:
        type = VK_IMAGE_VIEW_TYPE_2D;
        binding = 0;
        break;
    case VIEW_3D:
        type = VK_IMAGE_VIEW_TYPE_3D;
        binding = UINT32_MAX - 1;
        break;
    case VIEW_CUBE:
        type = VK_IMAGE_VIEW_TYPE_CUBE;
        binding = 6;
        break;
    case VIEW_CUBE_ARRAY:
        type = VK_IMAGE_VIEW_TYPE_CUBE_ARRAY;
        binding = UINT32_MAX - 2;
        break;
    case VIEW_ARRAY:
        type = VK_IMAGE_VIEW_TYPE_2D_ARRAY;
        binding = UINT32_MAX;
        break;
    default:
        type = VK_IMAGE_VIEW_TYPE_2D;
        binding = 1;
        break;
    }
    r->source = src;
    r->range = (ViewRange){((1u << count) - 1) << base, first, layers, binding};
    // These views have identity component mapping. A mip alias can have
    // a different format from the image it points into.
    r->format = format;
    if (texture->packed11 || (texture->pending_image11 && (texture != r || !texture->memory))) {
        // For an alias this field is only a marker. The source owns the charge.
        r->pending_image11 = texture->packed11 ? texture->bytes : texture->pending_image11;
        return VK_SUCCESS;
    }
    VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
                                  .image = texture->image,
                                  .viewType = type,
                                  .format = format,
                                  .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, base, count, first, layers}};
    if (texture->key.kind == DEPTH_STENCIL) {
        view.subresourceRange.aspectMask = VK_IMAGE_ASPECT_DEPTH_BIT;
        if (dimension == VIEW_DEPTH_FACE)
            view.subresourceRange.aspectMask = depth_range11(texture->format).aspectMask;
        r->format = texture->format;
    }
    VkImageViewUsageCreateInfo usage;
    if (texture->key.storage && format != texture->format) {
        usage = view_usage11(g, format, texture->key.attachment != 0);
        view.pNext = &usage;
    }
    if (texture == r) {
        VkImageView handle;
        CHECK(vkCreateImageView(g->device, &view, NULL, &handle));
        r->view = handle;
        return VK_SUCCESS;
    }
    for (MipView *v = texture->views; v; v = v->next) {
        if (v->format == format && !memcmp(&v->range, &r->range, sizeof(r->range))) {
            r->view = v->handle;
            return VK_SUCCESS;
        }
    }
    MipView *v = calloc(1, sizeof(*v));
    if (!v)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkResult status = vkCreateImageView(g->device, &view, NULL, &v->handle);
    if (status != VK_SUCCESS) {
        free(v);
        return status;
    }
    *v = (MipView){texture->views, r->range, format, v->handle};
    texture->views = v;
    r->view = v->handle;
    return VK_SUCCESS;
}

static int texture_view(Gpu *g, Resource *r, uint32_t src, uint32_t base, uint32_t count,
                        uint32_t first, uint32_t layers, uint32_t dimension) {
    return texture_view_as(g, r, src, base, count, first, layers, dimension,
                           g->material->objects[src].format);
}

static int restore_texture11(Gpu *g, uint32_t id);

int black_gpu_mip_view(Gpu *g, uint32_t id, uint32_t src, uint32_t base, uint32_t count,
                       uint32_t first, uint32_t layers, uint32_t dimension, uint32_t format) {
    if (!g->material || src >= g->material->count || !count || !layers)
        return VK_ERROR_INITIALIZATION_FAILED;
    const Resource *texture = &g->material->objects[src];
    if ((!texture->image && !texture->packed11) || base >= texture->levels ||
        count > texture->levels - base ||
        first >= texture->key.layers || layers > texture->key.layers - first ||
        (texture->key.depth ? dimension != VIEW_3D :
         !(dimension == VIEW_ARRAY || (dimension == VIEW_2D && texture->key.layers == 1) ||
          (dimension == VIEW_CUBE && texture->key.cube && !first && layers == 6) ||
          (dimension == VIEW_CUBE_ARRAY && texture->key.cube && !(first % 6) && !(layers % 6)))))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (dimension == VIEW_CUBE_ARRAY && !black_gpu_cube_array11(g))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (format >= sizeof(sample_formats) / sizeof(*sample_formats))
        return VK_ERROR_INITIALIZATION_FAILED;
    VkFormat vk = sample_formats[format].vk;
    if (vk != texture->format) {
        uint32_t members[5], n = storage_members11(texture->key.storage, members);
        while (n && members[n - 1] != format)
            --n;
        if (!n || !black_gpu_load_layout11(g, format).bytes)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
    }
    Resource *r;
    ResourceKey key = {.kind = MIP_ALIAS};
    CHECK(resource(g, id, key, 0, &r));
    return settle11(g, r, texture_view_as(g, r, src, base, count, first, layers, dimension, vk));
}

uint32_t black_gpu_storage11(Gpu *g) {
    return g && g->adapter->storage_rgba8 && (g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT) &&
           black_gpu_sample_layout(g, 28).bytes != 0;
}

int black_gpu_formatless11(const Gpu *g) { return g && g->write_any11; }

// Whether a shader can write a typed view of this format. The shaders name RGBA8. For any other
// format they need to leave it to the view.
uint32_t black_gpu_storage_format11(Gpu *g, uint32_t format) {
    if (format == 28)
        return black_gpu_storage11(g);
    if (!g || !g->device || !g->write_any11 || !(g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT) ||
        black_gpu_load_layout11(g, format).dim != 1)
        return 0;
    VkFormatProperties props;
    black_format_properties(g->physical, sample_formats[format].vk, &props);
    return (props.optimalTilingFeatures & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT) != 0;
}

static void trim_images11(Gpu *g, uint32_t heap) {
    struct Material *m = g->material;
    size_t before = m->bytes;
    for (unsigned i = 0; i < SAMPLER_STATE; ++i) {
        ResourceCache *pool = &m->cache[i];
        for (uint32_t j = pool->count; j-- > 0;) {
            Resource *r = &pool->objects[j];
            if (r->image && r->heap11 == heap) {
                destroy_resource(g, r);
                *r = pool->objects[--pool->count];
            }
        }
    }
    m->reclaimed11 = before - m->bytes;
}

// An exact ResourceKey hit keeps the image and all its views. On a miss
// a different image can inherit the allocation alone. Only take idle cache
// entries, never a retired image or a live binding. Destroy every old view
// and the image before binding at offset zero, starting from UNDEFINED.
static VkDeviceMemory take_image_memory11(Gpu *g, VkDeviceSize size, uint32_t type) {
    struct Material *m = g->material;
    const uint32_t kinds[] = {SAMPLED_TEXTURE, DEPTH_STENCIL};
    for (unsigned i = 0; i < sizeof(kinds) / sizeof(kinds[0]); ++i) {
        ResourceCache *pool = &m->cache[kinds[i]];
        for (unsigned j = pool->count; j-- > 0;) {
            Resource *old = &pool->objects[j];
            if (old->reusable11 != size || old->memory_type11 != type || !old->memory)
                continue;
            VkDeviceMemory memory = old->memory;
            old->memory = VK_NULL_HANDLE;
            destroy_resource(g, old);
            *old = pool->objects[--pool->count];
            ++m->reused_images11;
            m->reused_bytes11 += size;
            return memory;
        }
    }
    return VK_NULL_HANDLE;
}

static int bind_image11(Gpu *g, Resource *r) {
    struct Material *m = g->material;
    VkMemoryDedicatedRequirements dedicated = {.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_REQUIREMENTS};
    VkMemoryRequirements req;
    if (g->requirements2) {
        VkImageMemoryRequirementsInfo2 in = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_REQUIREMENTS_INFO_2,
                                             .image = r->image};
        VkMemoryRequirements2 out = {.sType = VK_STRUCTURE_TYPE_MEMORY_REQUIREMENTS_2, .pNext = &dedicated};
        vkGetImageMemoryRequirements2(g->device, &in, &out);
        req = out.memoryRequirements;
    } else {
        vkGetImageMemoryRequirements(g->device, r->image, &req);
    }
    m->required11 = req.size;
    CHECK(memory_type_for(g, req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &r->memory_type11, &r->heap11));
    r->reusable11 = g->requirements2 && !dedicated.requiresDedicatedAllocation ? req.size : 0;
    VkDeviceMemory memory = r->reusable11 ? take_image_memory11(g, req.size, r->memory_type11) : VK_NULL_HANDLE;
    if (!memory && r->reusable11 >= (1u << 20) && m->bytes >= (512u << 20))
        CHECK(reuse_idle11(g, req.size, r->memory_type11, &memory));
    if (!memory) {
        VkMemoryDedicatedAllocateInfo only = {.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,
                                               .image = r->image};
        VkMemoryAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                                     .pNext = dedicated.requiresDedicatedAllocation ? &only : NULL,
                                     .memoryTypeIndex = r->memory_type11, .allocationSize = req.size};
        int rc = allocate_device_memory(g, &info, &memory);
        if (rc == VK_ERROR_OUT_OF_DEVICE_MEMORY) {
            m->oom_heap11 = (int)r->heap11;
            trim_images11(g, r->heap11);
            if (m->reclaimed11)
                rc = allocate_device_memory(g, &info, &memory);
            if (rc == VK_ERROR_OUT_OF_DEVICE_MEMORY && m->bytes >= (512u << 20)) {
                size_t before = m->bytes;
                // The logical bytes are already reserved. A separate driver
                // allocation can still fail below the material budget.
                CHECK(relieve_images11(g, req.size, UINT32_MAX));
                if (m->bytes < before)
                    rc = allocate_device_memory(g, &info, &memory);
            }
            if (recover_memory(g, rc, req.size, 0))
                rc = allocate_device_memory(g, &info, &memory);
        }
        if (rc != VK_SUCCESS)
            return rc;
    }
    r->memory = memory;
    CHECK(vkBindImageMemory(g->device, r->image, memory, 0));
    if (r->key.kind == SAMPLED_TEXTURE)
        r->acquired_frame11 = g->frames;
    // Depth reserves the widest possible depth/stencil fallback before the
    // physical format is allocated. Return only the unused reservation.
    if (r->key.kind == DEPTH_STENCIL && req.size < r->bytes) {
        m->bytes -= r->bytes - req.size;
        r->bytes = req.size;
    }
    return VK_SUCCESS;
}

// Match the sampled and staging texture bounds in d3d11/material.rs.
enum { TEXTURE_LEVELS11 = 14, TEXTURE_SIDE11 = 1 << (TEXTURE_LEVELS11 - 1) };

#ifdef VK_EXT_host_image_copy
static int host_format11(Gpu *g, const Resource *r, const VkImageCreateInfo *image);
#endif

// Build the image description in one place for both creation and
// returning an unused or reproducible target to the unbound state.
static int texture_image11(Gpu *g, Resource *r) {
    r->host_transfer11 = 0;
    uint32_t depth = r->key.depth, cube = r->key.cube, layers = r->key.layers;
    uint32_t width = r->width, height = r->height, levels = r->levels, format = r->key.format;
    uint32_t storage = r->key.storage, attachment = r->key.attachment;
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                               .imageType = depth ? VK_IMAGE_TYPE_3D : VK_IMAGE_TYPE_2D,
                               .format = r->format,
                               .extent = {width, height, depth ? depth : 1},
                               .mipLevels = levels,
                               .flags = cube ? VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT : 0,
                               .arrayLayers = layers,
                               .samples = VK_SAMPLE_COUNT_1_BIT,
                               .tiling = VK_IMAGE_TILING_OPTIMAL,
                               .usage = VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT |
                                        VK_IMAGE_USAGE_SAMPLED_BIT |
                                        (storage ? VK_IMAGE_USAGE_STORAGE_BIT : 0)};
    if (attachment)
        image.usage |= VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    uint32_t members[5], count = 0;
    if (storage)
        count = storage_members11(storage, members);
    else if (attachment)
        count = color_members11(attachment, members);
    VkFormat views[5];
    VkImageFormatListCreateInfo list = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_LIST_CREATE_INFO,
                                        .pViewFormats = views};
    for (uint32_t i = 0; i < count; ++i)
        if (members[i] == format || (storage ? black_gpu_load_layout11(g, members[i]).bytes
                                             : color_caps11(g, members[i])))
            views[list.viewFormatCount++] = sample_formats[members[i]].vk;
    r->several = list.viewFormatCount > 1;
    if (r->several) {
        image.flags |= VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
        if (g->format_list12)
            image.pNext = &list;
    }
#ifdef VK_EXT_host_image_copy
    if (!storage && !attachment && !depth && host_format11(g, r, &image)) {
        image.usage |= VK_IMAGE_USAGE_HOST_TRANSFER_BIT_EXT;
        VkImage candidate;
        int rc = black_create_image(g->physical, g->device, &image, &candidate);
        if (!rc) {
            r->image = candidate;
            r->host_transfer11 = 1;
            r->host_next11 = 1;
            ++g->material->host_images11;
            return VK_SUCCESS;
        }
        if (rc != VK_ERROR_FORMAT_NOT_SUPPORTED && rc != VK_ERROR_FEATURE_NOT_PRESENT)
            return rc;
        image.usage &= ~VK_IMAGE_USAGE_HOST_TRANSFER_BIT_EXT;
    }
#endif
    return black_create_image(g->physical, g->device, &image, &r->image);
}

static int track_targets11(Resource *r) {
    r->attachment = calloc(r->levels, sizeof(Target));
    if (!r->attachment)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    for (uint32_t i = 0; i < r->levels; ++i) {
        r->attachment[i].image = r->image;
        r->attachment[i].mip = i;
    }
    return VK_SUCCESS;
}

static int primary_view11(Gpu *g, Resource *r, uint32_t id) {
    uint32_t layers = r->key.layers;
    uint32_t dimension = r->key.depth ? VIEW_3D : r->key.cube ? (layers == 6 ? VIEW_CUBE : VIEW_CUBE_ARRAY) :
                         layers > 1 ? VIEW_ARRAY : VIEW_2D;
    CHECK(texture_view(g, r, id, 0, r->levels, 0, layers, dimension));
    offer_idle11(g->material, r, 0);
    return VK_SUCCESS;
}

// The format is a typed one. `storage` and `attachment` are zero or the format of the resource, which
// may be typeless.
static int create_texture11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t depth,
                            uint32_t format, uint32_t levels, uint32_t layers, uint32_t cube,
                            uint32_t storage, uint32_t attachment) {
    if (!layers || layers > 2048 || (cube && (layers % 6 || width != height || depth)) ||
        !width || !height || width > TEXTURE_SIDE11 || height > TEXTURE_SIDE11 ||
        !levels || levels > TEXTURE_LEVELS11 ||
        !((width | height | depth) >> (levels - 1)))
        return VK_ERROR_INITIALIZATION_FAILED;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    uint32_t dim_limit = depth ? limits->maxImageDimension3D : limits->maxImageDimension2D;
    if (layers > limits->maxImageArrayLayers || width > dim_limit || height > dim_limit ||
        (cube && (width > limits->maxImageDimensionCube || (layers > 6 && !black_gpu_cube_array11(g)))) ||
        depth > dim_limit || (depth && format != 10 && format != 28 && format != 29 && format != 61) ||
        (storage && (layers != 1 || !black_gpu_storage_format11(g, format))))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    TexelBlock layout = black_gpu_load_layout11(g, format);
    uint32_t block = layout.bytes, dim = layout.dim;
    if (!block)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    size_t bytes = 0;
    for (uint32_t i = 0; i < levels; ++i)
        bytes += (size_t)blocks(mip_size(width, i), dim) * blocks(mip_size(height, i), dim) *
                 mip_size(depth, i) * block;
    Resource *r;
    ResourceKey key = {.kind = SAMPLED_TEXTURE, .width = width, .height = height,
                       .levels = levels, .format = format, .layers = layers, .cube = cube,
                       .storage = storage, .depth = depth, .attachment = attachment};
    // A scene can create its entire set of targets before issuing a single
    // command. Validate the VkImage at creation, even for the first scene.
    // Backing and hardware views are needed only on the first read, write
    // or target selection. A matching cache hit already has both.
    int defer = (storage || attachment) && !depth && layers == 1 &&
                bytes >= (1u << 20) && bytes <= (256u << 20);
    // An initial upload may stay packed, one layer at a time. Avoid
    // allocating an entire array only to discard it on the first face.
    size_t total = bytes * layers;
    if (!storage && !attachment && !depth && packable_block11(block) &&
        bytes >= (256u << 10) && bytes <= (64u << 20) && total <= (256u << 20) &&
        (total >= (16u << 20) || (g->material && g->material->bytes >= (512u << 20))))
        defer = 1;
    CHECK(resource(g, id, key, defer ? 0 : total, &r));
    if (r->image)
        return VK_SUCCESS;
    if (layers > sizeof(r->uploaded) / sizeof(r->uploaded[0])) {
        r->arrays = calloc(layers + levels, sizeof(*r->arrays));
        if (!r->arrays)
            return settle11(g, r, VK_ERROR_OUT_OF_HOST_MEMORY);
    }
    r->width = width;
    r->height = height;
    r->levels = levels;
    r->block_bytes = block;
    r->format = sample_formats[format].vk;
    int rc = texture_image11(g, r);
    if (rc == VK_SUCCESS && defer)
        r->pending_image11 = total;
    else if (rc == VK_SUCCESS)
        rc = bind_image11(g, r);
    if (rc != VK_SUCCESS)
        return settle11(g, r, rc);
    return settle11(g, r, primary_view11(g, r, id));
}

int black_gpu_texture(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t format,
                      uint32_t levels, uint32_t layers, uint32_t cube, uint32_t storage) {
    uint32_t members[5] = {format};
    if (storage)
        storage_members11(format, members);
    return create_texture11(g, id, width, height, 0, members[0], levels, layers, cube,
                            storage ? format : 0, 0);
}

int black_gpu_volume11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t depth,
                       uint32_t format, uint32_t levels, uint32_t storage) {
    if (!depth)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t members[5] = {format};
    if (storage)
        storage_members11(format, members);
    return create_texture11(g, id, width, height, depth, members[0], levels, 1, 0, storage ? format : 0, 0);
}

static int make_sampler(Gpu *g, Resource *r, VkBorderColor border) {
    uint32_t filter = r->key.filter, address = r->key.address;
    uint32_t compare = address >> 16;
    float bias = r->key.bias;
    int aniso = (filter & 0x40) != 0;
    float limit = g->adapter->max_lod_bias;
    VkSamplerCreateInfo info = {.sType = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,
                                .magFilter = filter & 4 ? VK_FILTER_LINEAR : VK_FILTER_NEAREST,
                                .minFilter = filter & 16 ? VK_FILTER_LINEAR : VK_FILTER_NEAREST,
                                .mipmapMode = filter & 1 ? VK_SAMPLER_MIPMAP_MODE_LINEAR
                                                         : VK_SAMPLER_MIPMAP_MODE_NEAREST,
                                .mipLodBias = bias < -limit ? -limit : bias > limit ? limit : bias,
                                .compareEnable = compare != 0,
                                .compareOp = compare ? (VkCompareOp)(compare - 1) : VK_COMPARE_OP_NEVER,
                                .minLod = r->key.min,
                                .maxLod = r->key.max,
                                .anisotropyEnable = aniso,
                                .maxAnisotropy = r->key.anisotropy,
                                .borderColor = border,
                                .addressModeU = (address & 15) - 1,
                                .addressModeV = ((address >> 4) & 15) - 1,
                                .addressModeW = ((address >> 8) & 15) - 1};
    VkSamplerReductionModeCreateInfo reduce = {
        .sType = VK_STRUCTURE_TYPE_SAMPLER_REDUCTION_MODE_CREATE_INFO,
        .reductionMode = filter & 0x80 ? VK_SAMPLER_REDUCTION_MODE_MAX : VK_SAMPLER_REDUCTION_MODE_MIN};
    if (filter & 0x100)
        info.pNext = &reduce;
    VkSampler sampler;
    CHECK(vkCreateSampler(g->device, &info, NULL, &sampler));
    r->sampler = sampler;
    return VK_SUCCESS;
}

int black_gpu_sampler(Gpu *g, uint32_t id, uint32_t filter, const uint32_t address[3],
                      float bias, float min, float max, uint32_t anisotropy, uint32_t compare) {
    int aniso = filter == 0x55;
    if ((!aniso && (filter & ~0x95u)) || !address ||
        ((filter & 0x80) ? (!compare || compare > 8) : compare != 0) ||
        (aniso && (!anisotropy || anisotropy > g->adapter->max_anisotropy)))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    for (int i = 0; i < 3; ++i)
        if (!address[i] || address[i] > 3)
            return VK_ERROR_FEATURE_NOT_PRESENT;
    Resource *r;
    ResourceKey key = {.kind = SAMPLER_STATE, .filter = filter,
                       .address = address[0] | (address[1] << 4) | (address[2] << 8) | (compare << 16),
                       .anisotropy = aniso ? anisotropy : 1, .bias = bias, .min = min, .max = max};
    CHECK(resource(g, id, key, 0, &r));
    if (r->sampler)
        return VK_SUCCESS;
    return settle11(g, r, make_sampler(g, r, VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK));
}

static int storage_buffer11(Gpu *g, uint32_t id, uint32_t size, uint32_t stride,
                            uint32_t bind, uint32_t format) {
    if (!g || !g->device || (bind != 8 && bind != 0x80 && bind != 0x88) ||
        !size || size > (64u << 20) || size % 4 || stride > 2048 ||
        stride % 4 || (stride && size % stride) || size > g->adapter->limits.maxStorageBufferRange)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r;
    ResourceKey key = {.kind = CONSTANT_BUFFER, .width = size, .storage = bind,
                       .layers = stride, .format = format};
    CHECK(resource(g, id, key, size, &r));
    if (r->uniform.buffer)
        return VK_SUCCESS;
    return settle11(g, r, host_buffer(g, &r->uniform, size, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT |
                                                            VK_BUFFER_USAGE_TRANSFER_DST_BIT));
}

int black_gpu_structured11(Gpu *g, uint32_t id, uint32_t size, uint32_t stride, uint32_t bind) {
    return storage_buffer11(g, id, size, stride, bind, 0);
}

int black_gpu_argument_buffer11(Gpu *g, uint32_t id, uint32_t size, uint32_t bind) {
    return storage_buffer11(g, id, size, 4, bind, 42); // DXGI_FORMAT_R32_UINT
}

static int uniform_buffer11(Gpu *g, HostBuffer *b, size_t size) {
    return host_buffer(g, b, size, VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT |
                       VK_BUFFER_USAGE_TRANSFER_DST_BIT | VK_BUFFER_USAGE_TRANSFER_SRC_BIT);
}

int black_gpu_uniform(Gpu *g, uint32_t id, uint32_t size) {
    if (!size || size > 65536 || size % 16)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r;
    ResourceKey key = {.kind = CONSTANT_BUFFER, .width = size};
    CHECK(resource(g, id, key, size, &r));
    if (r->uniform.buffer)
        return VK_SUCCESS;
    return settle11(g, r, uniform_buffer11(g, &r->uniform, size));
}

// D3D11 uniforms are written only by the CPU. host_buffer requires a visible,
// coherent mapping, so the slice bound for this draw is also its CPU copy.
static uint8_t *uniform_slice11(const Resource *r) {
    return (uint8_t *)r->uniform.mapped + r->uniform_offset;
}

// Keep earlier slices alive until the submission retires. Widening a shader
// range preserves the current contents, rotating for a full write replaces them.
static int resize_uniform11(Gpu *g, Resource *r, size_t range, size_t capacity, int preserve) {
    struct Material *m = g->material;
    if (g->pending || range > 65536 || range < r->key.width || capacity < range)
        return VK_ERROR_INITIALIZATION_FAILED;
    int space = reserve_bytes(g, capacity);
    CHECK(retry_reservation11(g, space, capacity, capacity));
    HostBuffer next = {0};
    int busy = in_flight(g, r->referenced);
    int rc = uniform_buffer11(g, &next, capacity);
    if (rc == VK_SUCCESS && busy)
        rc = retire_resource(g, r);
    if (rc != VK_SUCCESS) {
        free_host_buffer(g, &next);
        m->bytes -= capacity;
        return rc;
    }
    if (preserve) {
        memcpy(next.mapped, uniform_slice11(r), r->key.width);
        if (range > r->key.width)
            memset((uint8_t *)next.mapped + r->key.width, 0, range - r->key.width);
    }
    if (!busy) {
        free_host_buffer(g, &r->uniform);
        m->bytes -= r->bytes;
    }
    r->uniform = next;
    r->uniform.size = range; // Shader-visible size, distinct from the full allocation.
    r->bytes = capacity;
    r->uniform_offset = r->available = r->ring_used = 0;
    r->ring_batch = 0;
    r->serial = ++m->serial;
    return VK_SUCCESS;
}

static int rotate_uniform11(Gpu *g, Resource *r) {
    size_t align = g->adapter->limits.minUniformBufferOffsetAlignment;
    size_t range = r->uniform.size;
    size_t stride = (range + align - 1) & ~(align - 1);
    size_t slots = r->bytes / stride;
    if (r->ring_batch != g->batch) {
        // The slices of a batch still in flight, the current one included, stay.
        uint32_t used = in_flight(g, r->ring_batch) ? r->ring_used : 0;
        r->available = slots > used + 1 ? (uint32_t)slots - 1 - used : 0;
        r->ring_batch = g->batch;
        r->ring_used = 0;
    }
    if (!r->available) {
        size_t count = slots < 4 ? 8 : 2 * slots;
        if (count * stride > (64u << 20))
            count = (64u << 20) / stride;
        int rc = resize_uniform11(g, r, range, count * stride, 0);
        if (retry_material11(g, rc)) {
            CHECK(black_gpu_prior12(g, 1));
            if (!in_flight(g, r->referenced))
                return VK_SUCCESS; // The current slice is writable again.
            // Only the open recording's slices still need protection.
            if (slots > r->ring_used + 1) {
                r->available = (uint32_t)slots - r->ring_used - 1;
                return rotate_uniform11(g, r);
            }
            rc = resize_uniform11(g, r, range, count * stride, 0);
        }
        CHECK(rc);
        g->material->replaced11 = 1;
        r->ring_batch = g->batch;
        r->available = (uint32_t)count - 1;
    } else {
        --r->available;
        ++r->ring_used;
        r->uniform_offset += (uint32_t)stride;
        if (r->uniform_offset >= r->bytes)
            r->uniform_offset = 0;
    }
    r->offset_serial = ++g->material->serial;
    g->material->dirty = g->material->renamed11 = 1;
    return VK_SUCCESS;
}

static int seeding11(const Gpu *g);

int black_gpu_constants(Gpu *g, uint32_t id, const void *src, size_t size) {
    if (!g->material || id >= g->material->count || !src || g->pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = &g->material->objects[id];
    if (r->key.kind != CONSTANT_BUFFER || !r->uniform.buffer || size != r->key.width ||
        size > r->uniform.size)
        return VK_ERROR_INITIALIZATION_FAILED;
    g->stats.frame.upload_bytes += size;
    if (!r->key.storage) {
        if (!r->uniform.mapped)
            return VK_ERROR_INITIALIZATION_FAILED;
        if (in_flight(g, r->referenced))
            CHECK(rotate_uniform11(g, r));
        uint8_t *dst = uniform_slice11(r);
        memcpy(dst, src, size);
        if (r->uniform.size > size)
            memset(dst + size, 0, r->uniform.size - size);
        r->shadowed = seeding11(g);
    } else if (!in_flight(g, r->referenced)) {
        memcpy(r->uniform.mapped, src, size);
    } else {
        // Earlier draws must retain the previous contents.
        CHECK(begin(g));
        end_draw(g);
        r->referenced = g->batch;
        VkAccessFlags access = VK_ACCESS_SHADER_READ_BIT;
        if (r->key.storage & 0x80)
            access |= VK_ACCESS_SHADER_WRITE_BIT;
        VkBufferMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
                                         .srcAccessMask = access,
                                         .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                         .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                         .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                         .buffer = r->uniform.buffer,
                                         .size = size};
        vkCmdPipelineBarrier(g->cmd, g->adapter->shader_stages, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 1, &barrier, 0, NULL);
        // vkCmdUpdateBuffer accepts at most 65536 bytes per command.
        for (size_t offset = 0; offset < size; offset += 65536) {
            size_t bytes = size - offset;
            vkCmdUpdateBuffer(g->cmd, r->uniform.buffer, offset, bytes > 65536 ? 65536 : bytes,
                              (const uint8_t *)src + offset);
        }
        barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        barrier.dstAccessMask = access;
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, g->adapter->shader_stages,
                             0, 0, NULL, 1, &barrier, 0, NULL);
    }
    r->initialized = 1;
    return VK_SUCCESS;
}

enum { UPLOAD_PAGE11 = 256u << 10, MIN_UPLOAD11 = 64u << 10 };

static size_t upload_room11(const struct Material *m) {
    size_t room = m->limit - m->bytes;
    for (const Upload *page = m->uploads; page; page = page->next)
        room += page->staging.size;
    for (uint32_t j = 0; j < m->retired_count; ++j)
        room += m->retired[j].bytes;
    return room;
}

static Upload *reuse_upload11(Gpu *g, size_t size, size_t align) {
    struct Material *m = g->material;
    // A small update shouldn't pin a whole screen-sized page when the
    // batch has space left elsewhere. Keep the first ordinary fit cheap.
    Upload *best = NULL;
    size_t at = 0;
    for (Upload *u = m->uploads; u; u = u->next) {
        if (is_held12(g, u->batch))
            continue;
        size_t offset = u->batch == g->batch ? (u->cursor + align - 1) & ~(align - 1) : 0;
        if (offset > u->staging.size || size > u->staging.size - offset)
            continue;
        if (best && best->staging.size - at <= u->staging.size - offset)
            continue;
        best = u;
        at = offset;
        if (offset || u->staging.size <= IDLE_BLOCK11 || u->staging.size / 2 <= size)
            break;
    }
    if (best) {
        best->batch = g->batch;
        best->frame = g->frames;
        best->cursor = at;
    }
    return best;
}

static int try_upload_space(Gpu *g, size_t size, size_t align, size_t minimum, Upload **out) {
    struct Material *m = g->material;
    *out = reuse_upload11(g, size, align);
    if (*out)
        return VK_SUCCESS;
    size_t capacity = size < UPLOAD_PAGE11 ? UPLOAD_PAGE11 : size;
    int space = reserve_bytes(g, capacity);
    // Keep normal pooling until the budget is tight. Report the smaller
    // request even if it needs a fence before the next band can fit.
    if (space == VK_ERROR_OUT_OF_DEVICE_MEMORY && size < capacity && !held_material11(g)) {
        capacity = size < MIN_UPLOAD11 ? MIN_UPLOAD11 : size;
        if (capacity <= m->limit - m->bytes)
            space = reserve_bytes(g, capacity);
    }
    if (space == VK_ERROR_OUT_OF_DEVICE_MEMORY && minimum && g->pageout && m->host_goal11) {
        if (minimum < MIN_UPLOAD11)
            minimum = MIN_UPLOAD11;
        if (upload_room11(m) < minimum)
            space = retry_reservation11(g, space, capacity, minimum);
    }
    m->budget_denied11 = space == VK_ERROR_OUT_OF_DEVICE_MEMORY;
    if (space != VK_SUCCESS) {
        m->request11 = capacity;
        m->required11 = 0;
        m->oom_heap11 = -1;
        m->reclaimed11 = 0;
        return space;
    }
    Upload *u = calloc(1, sizeof(*u));
    int rc = u ? host_buffer(g, &u->staging, capacity,
                             VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT)
               : VK_ERROR_OUT_OF_HOST_MEMORY;
    if (rc != VK_SUCCESS) {
        m->bytes -= capacity;
        if (u) {
            free_host_buffer(g, &u->staging);
            free(u);
        }
        return rc;
    }
    u->batch = g->batch;
    u->frame = g->frames;
    u->next = m->uploads;
    m->uploads = *out = u;
    return VK_SUCCESS;
}

static int upload_space_min11(Gpu *g, size_t size, size_t align, size_t minimum, Upload **out) {
    int rc = try_upload_space(g, size, align, minimum, out);
    if (!retry_material11(g, rc))
        return rc;
    CHECK(black_gpu_prior12(g, 1));
    return try_upload_space(g, size, align, minimum, out);
}

static int upload_space(Gpu *g, size_t size, size_t align, Upload **out) {
    return upload_space_min11(g, size, align, size, out);
}

typedef struct {
    const uint8_t *data;
    size_t size;
    uint32_t pitch, slice;
} Pixels;

static void remember_clear11(Gpu *g, Resource *r) {
    r->attachment->plain11 = 1;
    offer_idle11(g->material, r, 1);
}

// The contents of an image are about to change.
static void touch11(Resource *r) {
    static uint64_t changes;
    r->changed = ++changes;
    r->host_next11 = 0;
    if (r->attachment)
        r->attachment->plain11 = 0;
}

static void mark_uploaded(Resource *r, uint32_t layer, uint32_t layers, uint32_t mask) {
    touch11(r);
    if (!r->arrays) {
        for (uint32_t i = layer; i < layer + layers; ++i)
            r->uploaded[i] |= mask;
        r->initialized = r->uploaded[0];
        for (uint32_t i = 1; i < r->key.layers; ++i)
            r->initialized &= r->uploaded[i];
        return;
    }
    // Count newly initialized slices per mip instead of rescanning the array on each upload.
    uint16_t *counts = r->arrays + r->key.layers;
    for (uint32_t i = layer; i < layer + layers; ++i) {
        uint32_t added = mask & ~r->arrays[i];
        r->arrays[i] |= mask;
        while (added) {
            uint32_t level = __builtin_ctz(added);
            if (++counts[level] == r->key.layers)
                r->initialized |= 1u << level;
            added &= added - 1;
        }
    }
}

static int zero_blocks11(Gpu *g, const Resource *src, uint32_t mip);
static void copy_zero_blocks11(Gpu *g, Resource *src, VkImageSubresourceRange range);

// A first partial write defines the whole mip. Never expose the previous
// occupant of a recycled image outside the new tile.
static void zero_before_copy(Gpu *g, Resource *dst, VkImageMemoryBarrier barrier) {
    if (sample_formats[dst->key.format].block.dim > 1) {
        copy_zero_blocks11(g, dst, barrier.subresourceRange);
    } else {
        VkClearColorValue zero = {0};
        vkCmdClearColorImage(g->cmd, barrier.image, barrier.newLayout, &zero, 1, &barrier.subresourceRange);
    }
    barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier.oldLayout = barrier.newLayout;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 0, NULL, 1, &barrier);
}

#include "cold11.h"
#include "host_image11.h"

enum UploadBand11 { NORMAL_UPLOAD11, FIRST_BAND11, NEXT_BAND11, INITIAL_UPLOAD11 };

static void record_pixels11(Gpu *g, Resource *r, uint32_t layer, uint32_t first, uint32_t count,
                            uint32_t mask, uint32_t written_mask, int zero, enum UploadBand11 band,
                            VkBuffer buffer, const VkBufferImageCopy *copies) {
    int written = written_mask != 0 || band == NEXT_BAND11;
    VkImageMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                                    .srcAccessMask = written ? VK_ACCESS_SHADER_READ_BIT : 0,
                                    .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                    .oldLayout = written ? VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL
                                                         : VK_IMAGE_LAYOUT_UNDEFINED,
                                    .newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                                    .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                    .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                    .image = r->image,
                                    .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, first, count, layer, 1}};
    vkCmdPipelineBarrier(g->cmd, written ? g->adapter->shader_stages : VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
                         VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, 1, &barrier);
    if (zero)
        zero_before_copy(g, r, barrier);
    vkCmdCopyBufferToImage(g->cmd, buffer, r->image, barrier.newLayout, count, copies);
    barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    barrier.newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, g->adapter->shader_stages,
                         0, 0, NULL, 0, NULL, 1, &barrier);
    if (!band)
        mark_uploaded(r, layer, 1, mask);
    r->referenced = g->batch;
}

static int pixels_from11(Gpu *g, uint32_t id, uint32_t base, uint32_t count, const uint32_t *box,
                         const Pixels *src, PackedRead11 *packed, enum UploadBand11 band, Resource *stage);

static int replace_pixels11(Gpu *g, uint32_t id, uint32_t base, uint32_t count,
                            const Pixels *src, Resource *stage);

static int pixels11(Gpu *g, uint32_t id, uint32_t base, uint32_t count,
                    const uint32_t *box, const Pixels *src, PackedRead11 *packed, enum UploadBand11 band) {
    return pixels_from11(g, id, base, count, box, src, packed, band, NULL);
}

static int pixels_from11(Gpu *g, uint32_t id, uint32_t base, uint32_t count, const uint32_t *box,
                         const Pixels *src, PackedRead11 *packed, enum UploadBand11 band, Resource *stage) {
    if (!g->material || id >= g->material->count || (!src && !packed) || !count || (box && count != 1))
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = &g->material->objects[id];
    // Public rectangles have four components. Only internal split uploads
    // carry two more for the first Z slice and the slice count.
    int volume_band = r->key.depth && (band == FIRST_BAND11 || band == NEXT_BAND11);
    if ((!r->image && !r->packed11) || base >= r->levels * r->key.layers ||
        (box && r->key.depth && !volume_band))
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t layer = r->key.layers == 1 ? 0 : base / r->levels;
    uint32_t first = base - layer * r->levels;
    if (count > r->levels - first)
        return VK_ERROR_INITIALIZATION_FAILED;
    // UpdateSubresource may spell out the full rectangle of a single mip.
    // Preserve the contents of partial rectangles. For a full replacement
    // validate every source byte before opening a new backing.
    if (box && (band == INITIAL_UPLOAD11 || stage) && !box[0] && !box[1] &&
        box[2] == mip_size(r->width, first) && box[3] == mip_size(r->height, first))
        box = NULL;
    int edit = r->packed11 && (r->examined11 || band != INITIAL_UPLOAD11 || box ||
                               base != r->packed11->base + r->packed11->count);
    if (edit && box)
        CHECK(restore_texture11(g, id));
    uint32_t mask = ((1u << count) - 1) << first;
    uint32_t written_mask = r->packed11 ? 0 : uploaded_mask(r, layer) & mask;
    uint32_t block = r->block_bytes, dim = sample_formats[r->key.format].block.dim;
    size_t align = block < 4 ? 4 : block;
    uint32_t x = box ? box[0] : 0, y = box ? box[1] : 0;
    VkBufferImageCopy copies[TEXTURE_LEVELS11];
    size_t bytes = 0;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t width = mip_size(r->width, first + i), height = mip_size(r->height, first + i);
        uint32_t w = box ? box[2] : width, h = box ? box[3] : height;
        if (!w || !h || w > width || x > width - w || h > height || y > height - h ||
            (dim > 1 && (x % 4 || y % 4 || (w % 4 && x + w != width) ||
                           (h % 4 && y + h != height))))
            return VK_ERROR_INITIALIZATION_FAILED;
        uint32_t depth = mip_size(r->key.depth, first + i);
        if (volume_band) {
            if (!box || !box[5] || box[5] > depth || box[4] > depth - box[5])
                return VK_ERROR_INITIALIZATION_FAILED;
            depth = box[5];
        }
        uint32_t row = blocks(w, dim) * block, plane = blocks(h, dim), rows = plane * depth;
        if (src) {
            size_t span = (size_t)(plane - 1) * src[i].pitch + row;
            size_t stride = src[i].slice ? src[i].slice : (size_t)plane * src[i].pitch;
            if (!src[i].data || src[i].pitch < row || stride < span ||
                src[i].size < (size_t)(depth - 1) * stride + span)
                return VK_ERROR_INITIALIZATION_FAILED;
        }
        bytes = (bytes + align - 1) & ~(align - 1);
        copies[i] = (VkBufferImageCopy){
            .bufferOffset = bytes,
            .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, first + i, layer, 1},
            .imageOffset = {(int32_t)x, (int32_t)y, volume_band ? (int32_t)box[4] : 0},
            .imageExtent = {w, h, depth}};
        bytes += (size_t)row * rows;
    }
    if (written_mask && written_mask != mask) {
        // A single image barrier requires the same old layout for all levels.
        for (uint32_t i = 0; i < count; ++i)
            CHECK(pixels_from11(g, id, base + i, 1, NULL, src ? src + i : NULL, packed, NORMAL_UPLOAD11, stage));
        return VK_SUCCESS;
    }
    if (edit && !box && src)
        return replace_pixels11(g, id, base, count, src, stage);
    // A full 4096² RGBA chain is larger than a single 64 MiB host buffer.
    if (bytes > (64u << 20) && count > 1) {
        CHECK(pixels_from11(g, id, base, 1, NULL, src, packed, NORMAL_UPLOAD11, stage));
        return pixels_from11(g, id, base + 1, count - 1, NULL, src ? src + 1 : NULL,
                             packed, NORMAL_UPLOAD11, stage);
    }
    if (bytes > (64u << 20))
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    if (band == INITIAL_UPLOAD11) {
        if (!box && (!base || r->packed11) && pack_texture11(g, r, base, count, bytes, src))
            return VK_SUCCESS;
        // A later range did not pack. Restore only the preceding subresources.
        if (r->packed11)
            CHECK(restore_texture11(g, id));
        band = NORMAL_UPLOAD11;
    }
    if (r->pending_image11) {
        CHECK(restore_texture11(g, id));
        // Replaying a deferred clear defined the backing. A subsequent
        // partial upload must preserve every pixel outside its rectangle.
        written_mask = uploaded_mask(r, layer) & mask;
    }
    // Restores traverse disjoint packets in reverse order on a new image.
    // Keep that sequence separate from public, consecutive first uploads.
    uint32_t next = 0;
    if (r->host_next11 && !band && !box && !written_mask && !stage) {
        if (packed)
            next = UINT32_MAX;
        else if (r->host_next11 == base + 1)
            next = base + count + 1;
    }
    // Also close the sequence on a banded or failed partial write.
    r->host_next11 = 0;
    int drained = 0, trimmed = 0;
retry_upload:
    CHECK(begin(g));
    end_draw(g);
    int zero = !band && !written_mask && box &&
               (box[2] != mip_size(r->width, first) || box[3] != mip_size(r->height, first));
    int rc = zero && dim > 1 ? zero_blocks11(g, r, first) : VK_SUCCESS;
    if (rc == VK_SUCCESS && stage) {
        // The source is already a coherent Vulkan buffer. Preserve its row
        // stride and page offset. The CPU need not observe this transfer.
        for (uint32_t i = 0; i < count; ++i) {
            copies[i].bufferOffset = stage->uniform_offset + (src[i].data - (uint8_t *)stage->uniform.mapped);
            copies[i].bufferRowLength = src[i].pitch / block * dim;
        }
        record_pixels11(g, r, layer, first, count, mask, written_mask, zero, band,
                        stage->uniform.buffer, copies);
        // A later readback may write this slice again in the same submission.
        VkBufferMemoryBarrier reuse = {.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
            .srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT, .dstAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
            .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED, .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
            .buffer = stage->uniform.buffer, .offset = stage->uniform_offset, .size = stage->uniform.size};
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 1, &reuse, 0, NULL);
        stage->referenced = g->batch;
        g->material->stage_bytes11 += bytes;
        return VK_SUCCESS;
    }
    Upload *u = NULL;
#ifdef VK_EXT_host_image_copy
    // Keep batched transfers when an existing page or the current budget
    // covers them. Otherwise avoid growing the pool, waiting or splitting.
    if (next && (g->material->bytes >= g->material->limit || bytes > g->material->limit - g->material->bytes) &&
        !(u = reuse_upload11(g, bytes, align))) {
        int host = host_upload11(g, r, src, packed, copies, count, bytes);
        if (!host) {
            mark_uploaded(r, layer, 1, mask);
            r->host_next11 = next;
            return VK_SUCCESS;
        }
        if (host != VK_NOT_READY)
            return host;
        next = 0;
    }
#endif
    int split = !stage && !band && !zero && bytes > MIN_UPLOAD11;
    size_t row = blocks(copies[0].imageExtent.width, dim) * block;
    // Defer pressure relief for a chain until a single level cannot fit.
    size_t minimum = !split ? bytes : count > 1 ? 0 : row;
    if (rc == VK_SUCCESS && !u)
        rc = upload_space_min11(g, bytes, align, minimum, &u);
    if (rc == VK_ERROR_OUT_OF_DEVICE_MEMORY && !drained) {
        CHECK(drain_budget11(g, &drained));
        if (drained)
            goto retry_upload;
    }
    // Never evict the destination, even on a partial update of an idle image.
    struct Material *m = g->material;
    if (rc == VK_ERROR_OUT_OF_DEVICE_MEMORY && m->budget_denied11 && minimum &&
        !trimmed && m->bytes >= (512u << 20)) {
        size_t floor = minimum < MIN_UPLOAD11 ? MIN_UPLOAD11 : minimum;
        size_t room = upload_room11(m);
        // Several screen-sized bands can otherwise force a queue drain
        // for every page. Unused and plain targets need no GPU read.
        if (split && room < bytes && room >= floor && bytes <= m->limit) {
            size_t before = m->bytes;
            trimmed = 1;
            CHECK(release_simple_images11(g, m->limit - bytes, id));
            if (m->bytes < before)
                goto retry_upload;
        }
        if (room < floor) {
            size_t before = m->bytes;
            trimmed = 1;
            CHECK(relieve_images11(g, floor - room, id));
            if (m->bytes < before)
                goto retry_upload;
        }
    }
    // Reuse the available transfer page in complete planes or block rows.
    // Split only full writes or updates of already initialized subresources.
    if (rc == VK_ERROR_OUT_OF_DEVICE_MEMORY && m->budget_denied11 && split) {
        if (count > 1) {
            CHECK(pixels11(g, id, base, 1, NULL, src, packed, NORMAL_UPLOAD11));
            return pixels11(g, id, base + 1, count - 1, NULL, src ? src + 1 : NULL, packed, NORMAL_UPLOAD11);
        }
        size_t room = upload_room11(m);
        VkExtent3D extent = copies[0].imageExtent;
        if (room >= MIN_UPLOAD11 && room >= row && room < bytes) {
            if (ledger_on())
                fprintf(stderr, "compat split11 frame=%" PRIu64 " id=%u format=%u width=%u height=%u"
                                " depth=%u bytes=%zu room=%zu packed=%d defined=%d\n",
                        g->frames, id, r->key.format, extent.width, extent.height, extent.depth,
                        bytes, room, packed != NULL, !!written_mask);
            uint32_t step = (uint32_t)(room / row) * dim;
            uint32_t rows = blocks(extent.height, dim);
            uint32_t planes = row * rows > room ? 1 : (uint32_t)(room / (row * rows));
            for (uint32_t z = 0; z < extent.depth; z += planes) {
                uint32_t depth = extent.depth - z;
                for (uint32_t at = 0; at < extent.height; at += step) {
                    uint32_t h = extent.height - at;
                    uint32_t rect[6] = {x, y + at, extent.width, h < step ? h : step,
                                        z, depth < planes ? depth : planes};
                    Pixels part;
                    if (src) {
                        size_t slice = src->slice ? src->slice : (size_t)rows * src->pitch;
                        size_t offset = (size_t)z * slice + (size_t)(at / dim) * src->pitch;
                        part = (Pixels){src->data + offset, src->size - offset, src->pitch, src->slice};
                    }
                    CHECK(pixels11(g, id, base, 1, rect, src ? &part : NULL, packed,
                                   (z || at) ? NEXT_BAND11 : FIRST_BAND11));
                }
            }
            // Publish initialization only after every band succeeded.
            mark_uploaded(r, layer, 1, mask);
            return VK_SUCCESS;
        }
    }
    if (rc != VK_SUCCESS)
        return rc;
    for (uint32_t i = 0; i < count; ++i) {
        VkBufferImageCopy *copy = &copies[i];
        copy->bufferOffset += u->cursor;
        uint8_t *dst = (uint8_t *)u->staging.mapped + copy->bufferOffset;
        uint32_t row = blocks(copy->imageExtent.width, dim) * block;
        uint32_t rows = blocks(copy->imageExtent.height, dim) * copy->imageExtent.depth;
        g->stats.frame.upload_bytes += (size_t)row * rows;
        if (packed) {
            if (!unpack_blocks11(packed, dst, (size_t)row * rows, block))
                return VK_ERROR_INITIALIZATION_FAILED;
            continue;
        }
        uint32_t planes = src[i].slice ? copy->imageExtent.depth : 1;
        uint32_t lines = src[i].slice ? blocks(copy->imageExtent.height, dim) : rows;
        for (uint32_t z = 0; z < planes; ++z) {
            const uint8_t *plane = src[i].data + (size_t)z * src[i].slice;
            if (row == src[i].pitch)
                memcpy(dst, plane, (size_t)row * lines);
            else
                for (uint32_t j = 0; j < lines; ++j)
                    memcpy(dst + j * row, plane + (size_t)j * src[i].pitch, row);
            dst += (size_t)row * lines;
        }
    }
    u->cursor += bytes;
    record_pixels11(g, r, layer, first, count, mask, written_mask, zero, band, u->staging.buffer, copies);
    r->host_next11 = next;
    return VK_SUCCESS;
}

static int attachment_views11(Gpu *g, Resource *r);
static int initial_clear11(Gpu *g, Resource *r);
static int primary_depth_view11(Gpu *g, Resource *r);

// Pending primary views and aliases retain their full dimension and range.
// Serials stay stable across retries. There can be no cached set or
// command referencing an image until binding and view creation both succeed.
static int bind_pending11(Gpu *g, uint32_t id) {
    struct Material *m = g->material;
    Resource *r = &m->objects[id];
    if (r->key.kind == MIP_ALIAS) {
        Resource *source = &m->objects[r->source];
        if (!source->serial || source->serial > r->serial)
            return VK_ERROR_INITIALIZATION_FAILED;
        CHECK(restore_texture11(g, r->source));
        ViewRange range = r->range;
        uint32_t dimension = range.binding == UINT32_MAX ? VIEW_ARRAY :
                             range.binding == UINT32_MAX - 1 ? VIEW_3D :
                             range.binding == UINT32_MAX - 2 ? VIEW_CUBE_ARRAY :
                             range.binding == 6 ? VIEW_CUBE : VIEW_2D;
        CHECK(texture_view_as(g, r, r->source, __builtin_ctz(range.mask), __builtin_popcount(range.mask),
                              range.first, range.layers, dimension, r->format));
    } else {
        if (!r->memory) {
            int rc, drained = 0;
            do {
                rc = charge_resource11(g, r->key, r->pending_image11, &drained);
            } while (rc == VK_NOT_READY);
            if (rc != VK_SUCCESS)
                return rc;
            r->bytes = r->pending_image11;
            rc = bind_image11(g, r);
            if (rc != VK_SUCCESS) {
                m->bytes -= r->bytes;
                r->bytes = 0;
                if (r->memory)
                    free_device_memory(g, r->memory);
                r->memory = VK_NULL_HANDLE;
                return rc;
            }
        }
        if (!r->view) {
            if (r->key.kind == DEPTH_STENCIL)
                CHECK(primary_depth_view11(g, r));
            else
                CHECK(primary_view11(g, r, id));
        }
        if (r->attachment) {
            CHECK(attachment_views11(g, r));
            if (r->attachment->plain11)
                CHECK(initial_clear11(g, r));
        }
    }
    r->pending_image11 = 0;
    return VK_SUCCESS;
}

int black_gpu_attachment11(Gpu *g, uint32_t id, uint32_t width, uint32_t height, uint32_t format,
                           uint32_t levels, uint32_t storage);

static size_t packed_span11(const Resource *r, uint32_t base, uint32_t count) {
    size_t bytes = 0;
    uint32_t dim = sample_formats[r->key.format].block.dim;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t level = (base + i) % r->levels;
        bytes += (size_t)r->block_bytes * blocks(mip_size(r->width, level), dim) *
                 blocks(mip_size(r->height, level), dim) * mip_size(r->key.depth, level);
    }
    return bytes;
}

// Keep the charged host snapshot until the operation that replaces it
// succeeds. Only a caller writing complete subresources may omit their
// prior contents. Preserve every other level, including in a shared packet.
typedef struct {
    Resource saved;
    size_t omitted;
} Restore11;

static int begin_restore11(Gpu *g, uint32_t id, Restore11 *t, uint32_t base, uint32_t count) {
    Resource *r = &g->material->objects[id];
    *t = (Restore11){.saved = *r};
    ResourceKey key = r->key;
    *r = (Resource){0};
    int rc = key.attachment
                 ? black_gpu_attachment11(g, id, key.width, key.height, key.attachment, key.levels, key.storage)
                 : create_texture11(g, id, key.width, key.height, key.depth, key.format, key.levels,
                                    key.layers, key.cube, key.storage, 0);
    if (rc != VK_SUCCESS)
        return rc;
    // Existing views and deferred clears name the logical generation.
    r->serial = t->saved.serial;
    for (const PackedLayer11 *p = t->saved.packed11; p && !rc; p = p->previous) {
        uint32_t end = p->base + p->count;
        uint32_t first = base > p->base ? base : p->base;
        uint32_t last = base + count < end ? base + count : end;
        PackedRead11 packed = {.src = p->data, .length = p->length};
        if (first >= last) {
            rc = pixels11(g, id, p->base, p->count, NULL, NULL, &packed, NORMAL_UPLOAD11);
        } else {
            size_t skipped = packed_span11(&t->saved, first, last - first);
            t->omitted += skipped;
            if (first == p->base && last == end)
                continue;
            if (first > p->base)
                rc = pixels11(g, id, p->base, first - p->base, NULL, NULL, &packed, NORMAL_UPLOAD11);
            if (!rc && !unpack_blocks11(&packed, NULL, skipped, r->block_bytes))
                rc = VK_ERROR_INITIALIZATION_FAILED;
            if (!rc && last < end)
                rc = pixels11(g, id, last, end - last, NULL, NULL, &packed, NORMAL_UPLOAD11);
        }
        free(packed.scratch);
        if (!rc && (packed.left || packed.length))
            rc = VK_ERROR_INITIALIZATION_FAILED;
    }
    return rc;
}

// A failed replacement may have recorded transfers for adjacent levels.
// If retiring them would itself need another allocation, finish the
// transfers first. Never drop the last valid snapshot for lack of a slot.
static int rollback_texture11(Gpu *g, uint32_t id) {
    struct Material *m = g->material;
    uint64_t batch = m->objects[id].referenced;
    if (in_flight(g, batch) && (is_held12(g, batch) || m->retired_count == m->retired_capacity)) {
        while (is_held12(g, batch))
            CHECK(black_gpu_prior12(g, 1));
        if (in_flight(g, batch)) {
            if (g->recording) {
                int target = 1;
#ifdef BLACK_DISPLAY
                target = !g->current->foreign;
#endif
                CHECK(black_gpu_submit12(g, target));
            }
            CHECK(black_gpu_complete(g, 1));
        }
    }
    return black_gpu_material_release(g, id);
}

static int finish_restore11(Gpu *g, uint32_t id, Restore11 *t, int rc) {
    Resource *r = &g->material->objects[id];
    if (rc == VK_SUCCESS) {
        if (t->saved.examined11)
            ++g->material->restores11;
        g->material->overwritten11 += t->omitted;
        destroy_resource(g, &t->saved);
    } else {
        if (r->serial) {
            int release = rollback_texture11(g, id);
            if (release != VK_SUCCESS) {
                destroy_resource(g, &t->saved);
                return release;
            }
        }
        *r = t->saved;
    }
    return rc;
}

static int restore_texture11(Gpu *g, uint32_t id) {
    Resource *r = &g->material->objects[id];
    if (r->pending_image11)
        return bind_pending11(g, id);
    if (!r->packed11)
        return VK_SUCCESS;
    Restore11 t;
    int rc = begin_restore11(g, id, &t, 0, 0);
    return finish_restore11(g, id, &t, rc);
}

static int replace_pixels11(Gpu *g, uint32_t id, uint32_t base, uint32_t count,
                            const Pixels *src, Resource *stage) {
    Restore11 t;
    int rc = begin_restore11(g, id, &t, base, count);
    if (!rc) {
        int whole = !base && count == t.saved.levels && t.saved.key.layers == 1;
        enum UploadBand11 band = !stage && whole && !t.saved.examined11 ? INITIAL_UPLOAD11 : NORMAL_UPLOAD11;
        rc = pixels_from11(g, id, base, count, NULL, src, NULL, band, stage);
    }
    return finish_restore11(g, id, &t, rc);
}

// A later bind may need to make space. Protect both ends of a copy, all
// render targets or the entire descriptor set, including their view owners.
static int restore_group11(Gpu *g, const uint32_t *ids, uint32_t count) {
    struct Material *m = g->material;
    m->pins11 = ids;
    m->pin_count11 = count;
    int rc = VK_SUCCESS;
    for (uint32_t i = 0; i < count && !rc; ++i) {
        if (ids[i] == UINT32_MAX)
            continue;
        if (ids[i] >= m->count || !m->objects[ids[i]].serial)
            rc = VK_ERROR_INITIALIZATION_FAILED;
        else
            rc = restore_texture11(g, ids[i]);
    }
    m->pins11 = NULL;
    m->pin_count11 = 0;
    return rc;
}

int black_gpu_pixels(Gpu *g, uint32_t id, uint32_t base, uint32_t count,
                     const uint32_t box[4], const Pixels *src) {
    return pixels11(g, id, base, count, box, src, NULL, INITIAL_UPLOAD11);
}

typedef struct {
    uint32_t src, dst, src_layer, dst_layer, layers, src_mip, dst_mip, levels;
    uint32_t sx, sy, dx, dy, width, height, dst_width, dst_height;
} TextureCopy;

static int valid_copy_range(const Resource *r, uint32_t layer, uint32_t layers,
                            uint32_t mip, uint32_t levels) {
    if (!r)
        return !layer && !mip && layers == 1 && levels == 1;
    return r->serial && (r->image || r->packed11) && layer < r->key.layers && layers <= r->key.layers - layer &&
           mip < r->levels && levels <= r->levels - mip;
}

// A full CopyResource can share an immutable upload until either side
// needs hardware storage. Never share the mutable resource or its views.
// Initial uploads are consecutive from zero. Evicted snapshots may have
// holes and must use the ordinary copy path to define missing levels.
static int copy_packed11(Gpu *g, const TextureCopy *c, const Resource *src, Resource *dst) {
    if (!src || !dst || !src->packed11 || src->examined11 || src->key.depth ||
        (!dst->packed11 && !dst->pending_image11) || dst->memory ||
        memcmp(&src->key, &dst->key, sizeof(src->key)) ||
        c->sx || c->sy || c->dx || c->dy || c->levels != src->levels || c->layers != src->key.layers ||
        c->width != src->width || c->height != src->height ||
        c->dst_width != c->width || c->dst_height != c->height ||
        src->packed11->base + src->packed11->count != src->levels * src->key.layers)
        return 0;
    uint64_t serial = dst->serial;
    ++src->packed11->refs;
    g->material->packed_shared11 += src->bytes;
    destroy_resource(g, dst);
    *dst = (Resource){.key = src->key, .source = c->dst, .serial = serial, .format = src->format,
                      .width = src->width, .height = src->height, .levels = src->levels,
                      .block_bytes = src->block_bytes, .packed11 = src->packed11, .bytes = src->bytes};
    return 1;
}

static VkImageMemoryBarrier copy_transition(const Resource *r, uint32_t layer, uint32_t layers,
                                           uint32_t mip, uint32_t levels, int write, int discard) {
    return (VkImageMemoryBarrier){
        .sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .srcAccessMask = discard ? 0 : VK_ACCESS_SHADER_READ_BIT,
        .dstAccessMask = write ? VK_ACCESS_TRANSFER_WRITE_BIT : VK_ACCESS_TRANSFER_READ_BIT,
        .oldLayout = discard ? VK_IMAGE_LAYOUT_UNDEFINED : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        .newLayout = write ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
        .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .image = r->image,
        .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, mip, levels, layer, layers}};
}

#include "residency11.h"

// Vulkan cannot clear block-compressed images. Reuse one zero mip across layers and copies.
static int zero_blocks11(Gpu *g, const Resource *src, uint32_t mip) {
    struct Material *m = g->material;
    size_t bytes = (size_t)blocks(mip_size(src->width, mip), 4) *
                   blocks(mip_size(src->height, mip), 4) * src->block_bytes;
    if (m->zero_batch == g->batch && m->zero_blocks.size >= bytes)
        return VK_SUCCESS;
    Upload *u;
    CHECK(upload_space(g, bytes, 16, &u));
    m->zero_blocks = (VkBufferMemoryBarrier){.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
                                              .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                              .dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT,
                                              .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                              .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                              .buffer = u->staging.buffer,
                                              .offset = u->cursor,
                                              .size = bytes};
    vkCmdFillBuffer(g->cmd, u->staging.buffer, u->cursor, bytes, 0);
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 1, &m->zero_blocks, 0, NULL);
    u->cursor += bytes;
    m->zero_batch = g->batch;
    return VK_SUCCESS;
}

static void copy_zero_blocks11(Gpu *g, Resource *src, VkImageSubresourceRange range) {
    const VkBufferMemoryBarrier *zero = &g->material->zero_blocks;
    VkBufferImageCopy regions[16];
    uint32_t n = 0;
    for (uint32_t i = range.baseArrayLayer; i < range.baseArrayLayer + range.layerCount; ++i) {
        for (uint32_t j = range.baseMipLevel; j < range.baseMipLevel + range.levelCount; ++j) {
            regions[n++] = (VkBufferImageCopy){
                .bufferOffset = zero->offset,
                .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, j, i, 1},
                .imageExtent = {mip_size(src->width, j), mip_size(src->height, j), 1}};
            if (n == sizeof(regions) / sizeof(*regions)) {
                vkCmdCopyBufferToImage(g->cmd, zero->buffer, src->image,
                                       VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, n, regions);
                n = 0;
            }
        }
    }
    if (n)
        vkCmdCopyBufferToImage(g->cmd, zero->buffer, src->image,
                               VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, n, regions);
}

static int prepare_copy_source11(Gpu *g, Resource *src, const TextureCopy *c, uint32_t missing) {
    int compressed = sample_formats[src->key.format].block.dim > 1;
    if (compressed)
        CHECK(zero_blocks11(g, src, __builtin_ctz(missing)));
    uint32_t end = c->src_layer + c->layers;
    for (uint32_t layer = c->src_layer, next; layer < end; layer = next) {
        uint32_t fresh = missing & ~uploaded_mask(src, layer);
        next = layer + 1;
        while (next < end && (missing & ~uploaded_mask(src, next)) == fresh)
            ++next;
        uint32_t last = c->src_mip + c->levels;
        for (uint32_t mip = c->src_mip, stop; mip < last; mip = stop) {
            uint32_t clear = (fresh >> mip) & 1;
            stop = mip + 1;
            while (stop < last && ((fresh >> stop) & 1) == clear)
                ++stop;
            VkImageMemoryBarrier b = copy_transition(src, layer, next - layer, mip, stop - mip, 0, 0);
            VkPipelineStageFlags stage = g->adapter->shader_stages;
            if (clear) {
                VkImageMemoryBarrier write =
                    copy_transition(src, layer, next - layer, mip, stop - mip, 1, 1);
                vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                                     0, 0, NULL, 0, NULL, 1, &write);
                if (compressed) {
                    copy_zero_blocks11(g, src, write.subresourceRange);
                } else {
                    VkClearColorValue zero = {0};
                    vkCmdClearColorImage(g->cmd, src->image, write.newLayout, &zero, 1,
                                         &write.subresourceRange);
                }
                b.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
                b.oldLayout = write.newLayout;
                stage = VK_PIPELINE_STAGE_TRANSFER_BIT;
            }
            vkCmdPipelineBarrier(g->cmd, stage, VK_PIPELINE_STAGE_TRANSFER_BIT,
                                 0, 0, NULL, 0, NULL, 1, &b);
        }
        if (fresh)
            mark_uploaded(src, layer, next - layer, fresh);
    }
    return VK_SUCCESS;
}

// D3D11 can sample a texture that nobody wrote. Give the levels of this view that
// still lack contents zeros, as its drivers do. Returns 1 when something changed.
int black_gpu_fill_view11(Gpu *g, uint32_t id) {
    struct Material *m = g->material;
    if (!m || id >= m->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(restore_texture11(g, id));
    const Resource *view = &m->objects[id];
    if (view->key.kind == CONSTANT_BUFFER || view->key.kind == GEOMETRY_ALIAS11 || !view->view || !view->range.mask || !view->range.layers)
        return 0;
    Resource *image = &m->objects[view->source];
    if (image->key.kind == DEPTH_STENCIL || !image->image || image->serial > view->serial)
        return 0;
    TextureCopy c = {.src_layer = view->range.first, .layers = view->range.layers,
                     .src_mip = (uint32_t)__builtin_ctz(view->range.mask),
                     .levels = (uint32_t)__builtin_popcount(view->range.mask)};
    uint32_t missing = 0;
    for (uint32_t i = 0; i < c.layers; ++i)
        missing |= view->range.mask & ~uploaded_mask(image, c.src_layer + i);
    if (!missing)
        return 0;
    CHECK(begin(g));
    end_draw(g);
    CHECK(prepare_copy_source11(g, image, &c, missing));
    VkImageMemoryBarrier ready = copy_transition(image, c.src_layer, c.layers, c.src_mip, c.levels, 0, 0);
    ready.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    ready.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    ready.newLayout = ready.oldLayout;
    ready.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, g->adapter->shader_stages,
                         0, 0, NULL, 0, NULL, 1, &ready);
    image->referenced = g->batch;
    return 1;
}

static int blits11(Gpu *g, VkFormat format, VkFilter *filter) {
    VkFormatProperties props;
    black_format_properties(g->physical, format, &props);
    const VkFormatFeatureFlags blit = VK_FORMAT_FEATURE_BLIT_SRC_BIT | VK_FORMAT_FEATURE_BLIT_DST_BIT;
    *filter = props.optimalTilingFeatures & VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT
                  ? VK_FILTER_LINEAR : VK_FILTER_NEAREST;
    return (props.optimalTilingFeatures & blit) == blit;
}

// Fills the smaller levels of a view, each one from the level above.
int black_gpu_mips11(Gpu *g, uint32_t id) {
    struct Material *m = g->material;
    if (!m || id >= m->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(restore_texture11(g, id));
    if (!m->objects[id].view)
        return VK_ERROR_INITIALIZATION_FAILED;
    const ViewRange range = m->objects[id].range;
    Resource *image = &m->objects[m->objects[id].source];
    if (!image->image || !range.mask || !range.layers || image->key.kind != SAMPLED_TEXTURE)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkFilter filter;
    if (!blits11(g, image->format, &filter))
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    uint32_t base = __builtin_ctz(range.mask), end = base + __builtin_popcount(range.mask);
    if (end - base < 2)
        return VK_SUCCESS;
    TextureCopy c = {.src_layer = range.first, .layers = range.layers, .src_mip = base, .levels = 1};
    uint32_t missing = 0;
    for (uint32_t i = 0; i < c.layers; ++i)
        missing |= 1u << base & ~uploaded_mask(image, range.first + i);
    CHECK(begin(g));
    end_draw(g);
    CHECK(prepare_copy_source11(g, image, &c, missing));
    for (uint32_t i = base + 1; i < end; ++i) {
        VkImageMemoryBarrier level = copy_transition(image, range.first, range.layers, i, 1, 1, 1);
        vkCmdPipelineBarrier(g->cmd, g->adapter->shader_stages, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 0, NULL, 1, &level);
        VkImageBlit blit = {
            .srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, i - 1, range.first, range.layers},
            .srcOffsets = {{0}, {(int32_t)mip_size(image->width, i - 1), (int32_t)mip_size(image->height, i - 1),
                                 (int32_t)mip_size(image->key.depth, i - 1)}},
            .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, i, range.first, range.layers},
            .dstOffsets = {{0}, {(int32_t)mip_size(image->width, i), (int32_t)mip_size(image->height, i),
                                 (int32_t)mip_size(image->key.depth, i)}}};
        vkCmdBlitImage(g->cmd, image->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, image->image,
                       VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &blit, filter);
        level.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
        level.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
        level.oldLayout = level.newLayout;
        level.newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 0, NULL, 1, &level);
    }
    VkImageMemoryBarrier ready = copy_transition(image, range.first, range.layers, base, end - base, 0, 0);
    ready.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    ready.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    ready.newLayout = ready.oldLayout;
    ready.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, g->adapter->shader_stages,
                         0, 0, NULL, 0, NULL, 1, &ready);
    image->referenced = g->batch;
    mark_uploaded(image, range.first, range.layers, range.mask);
    return VK_SUCCESS;
}

static int copy_texture_ready11(Gpu *g, const TextureCopy *c);

int black_gpu_copy_texture11(Gpu *g, const TextureCopy *c) {
    struct Material *m = g->material;
    if (!m || !c || !c->width || !c->height || !c->layers || !c->levels || c->levels > TEXTURE_LEVELS11 ||
        (c->src != UINT32_MAX && c->src >= m->count) ||
        (c->dst != UINT32_MAX && c->dst >= m->count))
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *src = c->src == UINT32_MAX ? NULL : &m->objects[c->src];
    Resource *dst = c->dst == UINT32_MAX ? NULL : &m->objects[c->dst];
    if (!valid_copy_range(src, c->src_layer, c->layers, c->src_mip, c->levels) ||
        !valid_copy_range(dst, c->dst_layer, c->layers, c->dst_mip, c->levels) ||
        (src == dst && (c->levels != 1 || c->layers != 1 ||
                       (c->src_mip == c->dst_mip && c->src_layer == c->dst_layer))) ||
        ((!src || !dst) && !g->current->image))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (copy_packed11(g, c, src, dst))
        return VK_SUCCESS;
    // A region can cover whole destination mips without covering the
    // source. Elide only contiguous ranges of complete subresources.
    if (dst && dst != src && dst->packed11 && !c->dx && !c->dy &&
        c->width == c->dst_width && c->height == c->dst_height &&
        c->width == mip_size(dst->width, c->dst_mip) && c->height == mip_size(dst->height, c->dst_mip) &&
        (c->layers == 1 || c->levels == dst->levels)) {
        Restore11 t;
        uint32_t ids[] = {c->src, c->dst};
        m->pins11 = ids;
        m->pin_count11 = 2;
        int rc = begin_restore11(g, c->dst, &t, c->dst_layer * dst->levels + c->dst_mip,
                                 c->levels * c->layers);
        m->pins11 = NULL;
        m->pin_count11 = 0;
        if (!rc)
            rc = copy_texture_ready11(g, c);
        return finish_restore11(g, c->dst, &t, rc);
    }
    return copy_texture_ready11(g, c);
}

static int copy_texture_ready11(Gpu *g, const TextureCopy *c) {
    struct Material *m = g->material;
    CHECK(restore_group11(g, (uint32_t[]){c->src, c->dst}, 2));
    Resource *src = c->src == UINT32_MAX ? NULL : &m->objects[c->src];
    Resource *dst = c->dst == UINT32_MAX ? NULL : &m->objects[c->dst];
    uint32_t depth = 1;
    if ((src && src->key.depth) || (dst && dst->key.depth)) {
        if (!src || !dst || !src->key.depth || !dst->key.depth || c->sx || c->sy || c->dx || c->dy ||
            c->width != mip_size(src->width, c->src_mip) ||
            c->width != mip_size(dst->width, c->dst_mip) ||
            c->height != mip_size(src->height, c->src_mip) ||
            c->height != mip_size(dst->height, c->dst_mip))
            return VK_ERROR_INITIALIZATION_FAILED;
        depth = mip_size(src->key.depth, c->src_mip);
        if (depth != mip_size(dst->key.depth, c->dst_mip))
            return VK_ERROR_INITIALIZATION_FAILED;
    }
    uint32_t mask = (1u << c->levels) - 1;
    VkImageMemoryBarrier barriers[2];
    uint32_t n = 0, missing = 0;
    if (src) {
        uint32_t read = mask << c->src_mip;
        uint32_t available = c->layers == 1 ? uploaded_mask(src, c->src_layer) : src->initialized;
        missing = read & ~available;
        barriers[n++] = copy_transition(src, c->src_layer, c->layers, c->src_mip, c->levels, 0, 0);
    }
    int zero = 0;
    if (dst) {
        // Multiple levels or layers are copied only by a full CopyResource.
        int discard = c->levels > 1 || c->layers > 1 ||
                      !(uploaded_mask(dst, c->dst_layer) & (1u << c->dst_mip));
        zero = discard &&
               (c->dst_width != mip_size(dst->width, c->dst_mip) ||
                c->dst_height != mip_size(dst->height, c->dst_mip));
        barriers[n++] = copy_transition(dst, c->dst_layer, c->layers, c->dst_mip, c->levels, 1, discard);
    }
    if (!src)
        CHECK(define_window(g));
    if (!src || !dst) {
        CHECK(prepare(g, src ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
    } else {
        CHECK(begin(g));
        end_draw(g);
    }
    if (zero && sample_formats[dst->key.format].block.dim > 1)
        CHECK(zero_blocks11(g, dst, c->dst_mip));
    if (missing)
        CHECK(prepare_copy_source11(g, src, c, missing));
    // VkImageCopy has a single extent. For differently sized BC edges,
    // transfer the same blocks via a fresh range in the batch upload buffer.
    VkBufferMemoryBarrier tile = {0};
    if (c->width != c->dst_width || c->height != c->dst_height) {
        if (!src || !dst || c->levels != 1 || c->layers != 1 || depth != 1)
            return VK_ERROR_INITIALIZATION_FAILED;
        uint32_t dim = sample_formats[src->key.format].block.dim;
        if (dim <= 1 || blocks(c->width, dim) != blocks(c->dst_width, dim) ||
            blocks(c->height, dim) != blocks(c->dst_height, dim))
            return VK_ERROR_INITIALIZATION_FAILED;
        size_t bytes = (size_t)blocks(c->width, dim) * blocks(c->height, dim) * src->block_bytes;
        Upload *u;
        CHECK(upload_space(g, bytes, 16, &u));
        tile = (VkBufferMemoryBarrier){.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
                                       .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                       .dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT,
                                       .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                       .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                       .buffer = u->staging.buffer,
                                       .offset = u->cursor,
                                       .size = bytes};
        u->cursor += bytes;
    }
    VkImageCopy copies[TEXTURE_LEVELS11];
    for (uint32_t i = 0; i < c->levels; ++i) {
        copies[i] = (VkImageCopy){
            .srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, c->src_mip + i, c->src_layer, c->layers},
            .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, c->dst_mip + i, c->dst_layer, c->layers},
            .srcOffset = {(int32_t)c->sx, (int32_t)c->sy, 0},
            .dstOffset = {(int32_t)c->dx, (int32_t)c->dy, 0},
            .extent = {mip_size(c->width, i), mip_size(c->height, i), mip_size(depth, i)}};
    }
    // A mixed source is already in TRANSFER_SRC but still needs its post-copy transition.
    uint32_t first = missing != 0;
    vkCmdPipelineBarrier(g->cmd, g->adapter->shader_stages | VK_PIPELINE_STAGE_TRANSFER_BIT,
                         VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0, NULL, 0, NULL, n - first, barriers + first);
    if (zero)
        zero_before_copy(g, dst, barriers[n - 1]);
    if (c->width == (src ? mip_size(src->width, c->src_mip) : g->extent.width) &&
        c->height == (src ? mip_size(src->height, c->src_mip) : g->extent.height))
        ++g->stats.frame.full_copies;
    if (tile.buffer) {
        VkBufferImageCopy region = {.bufferOffset = tile.offset,
                                    .imageSubresource = copies[0].srcSubresource,
                                    .imageOffset = copies[0].srcOffset,
                                    .imageExtent = copies[0].extent};
        vkCmdCopyImageToBuffer(g->cmd, src->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, tile.buffer, 1, &region);
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 1, &tile, 0, NULL);
        region.imageSubresource = copies[0].dstSubresource;
        region.imageOffset = copies[0].dstOffset;
        region.imageExtent = (VkExtent3D){c->dst_width, c->dst_height, 1};
        vkCmdCopyBufferToImage(g->cmd, tile.buffer, dst->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);
    } else {
        vkCmdCopyImage(g->cmd, src ? src->image : g->current->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                       dst ? dst->image : g->current->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                       c->levels, copies);
    }
    for (uint32_t i = 0; i < n; ++i) {
        barriers[i].srcAccessMask = barriers[i].dstAccessMask;
        barriers[i].dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
        barriers[i].oldLayout = barriers[i].newLayout;
        barriers[i].newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    }
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, g->adapter->shader_stages,
                         0, 0, NULL, 0, NULL, n, barriers);
    if (src)
        src->referenced = g->batch;
    if (dst) {
        dst->referenced = g->batch;
        mark_uploaded(dst, c->dst_layer, c->layers, mask << c->dst_mip);
    }
    return VK_SUCCESS;
}

int black_gpu_stage_buffer(Gpu *g, uint32_t id, uint32_t size) {
    if (!size || size > (64u << 20))
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r;
    ResourceKey key = {.kind = STAGING_BUFFER, .width = size};
    CHECK(resource(g, id, key, size, &r));
    if (r->uniform.buffer)
        return VK_SUCCESS;
    return settle11(g, r, read_buffer(g, &r->uniform, size, VK_BUFFER_USAGE_TRANSFER_DST_BIT |
                                                             VK_BUFFER_USAGE_TRANSFER_SRC_BIT));
}

typedef struct {
    uint32_t src, level, x, y, width, height, offset, pitch;
} StageCopy;

// The host snapshot is authoritative while a texture has no backing.
// Decode straight into a free coherent slice. A busy destination must
// remain ordered with its prior accesses through the usual GPU path.
static int read_packed11(Gpu *g, const Resource *src, Resource *dst, const StageCopy *c,
                         const uint8_t *preserve, uint32_t dim, uint32_t width, uint32_t depth) {
    if (!dst->uniform.mapped || in_flight(g, dst->referenced))
        return VK_NOT_READY;
    const PackedLayer11 *p = src->packed11;
    while (p && (c->level < p->base || c->level - p->base >= p->count))
        p = p->previous;
    if (!p)
        return VK_NOT_READY; // Missing levels require the normal initialization rules.
    size_t block = src->block_bytes, pitch = (size_t)blocks(width, dim) * block;
    size_t row = (size_t)blocks(c->width, dim) * block;
    size_t rows = (size_t)blocks(c->height, dim) * depth;
    size_t skip = (c->y / dim) * pitch + (c->x / dim) * block;
    skip += packed_span11(src, p->base, c->level - p->base);
    PackedRead11 read = {.src = p->data, .length = p->length};
    // Get any scratch space before changing the destination. Small mips
    // and single run packets never need a dictionary.
    size_t height = mip_size(src->height, c->level % src->levels);
    if (p->length > sizeof(uint32_t) + block && pitch * blocks(height, dim) * depth >= MIN_DICTIONARY11) {
        read.scratch = malloc(HISTORY11);
        if (!read.scratch)
            return VK_NOT_READY;
    }
    uint8_t *mapped = dst->uniform.mapped;
    if (preserve && mapped != preserve)
        memcpy(mapped, preserve, dst->uniform.size);
    int ok = unpack_blocks11(&read, NULL, skip, block);
    if (ok && row == pitch && row == c->pitch) {
        ok = unpack_blocks11(&read, mapped + c->offset, rows * row, block);
    } else {
        for (size_t i = 0; ok && i < rows; ++i) {
            if (i && pitch != row)
                ok = unpack_blocks11(&read, NULL, pitch - row, block);
            if (ok)
                ok = unpack_blocks11(&read, mapped + c->offset + i * c->pitch, row, block);
        }
    }
    free(read.scratch);
    if (!ok)
        return VK_ERROR_INITIALIZATION_FAILED;
    dst->referenced = 0;
    dst->initialized = 1;
    g->material->packed_reads11 += rows * row;
    return VK_SUCCESS;
}

int black_gpu_stage_copy(Gpu *g, uint32_t id, const StageCopy *c, const uint8_t *preserve) {
    struct Material *m = g->material;
    if (!m || !c || id >= m->count || m->objects[id].key.kind != STAGING_BUFFER)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *dst = &m->objects[id];
    HostBuffer *buf = &dst->uniform;
    Resource *src = NULL;
    uint32_t layer = 0, level = c->level;
    uint32_t width = g->extent.width, height = g->extent.height, block = 4;
    int missing = 0;
    if (c->src != UINT32_MAX) {
        if (c->src >= m->count)
            return VK_ERROR_INITIALIZATION_FAILED;
        src = &m->objects[c->src];
        if (src->key.kind != SAMPLED_TEXTURE || !src->block_bytes || (!src->image && !src->packed11) ||
            level >= src->levels * src->key.layers)
            return VK_ERROR_INITIALIZATION_FAILED;
        if (src->key.layers != 1) {
            layer = level / src->levels;
            level %= src->levels;
        }
        width = mip_size(src->width, level);
        height = mip_size(src->height, level);
        block = src->block_bytes;
    } else if (c->level || !g->current->image) {
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    uint32_t dim = src ? sample_formats[src->key.format].block.dim : 1;
    uint32_t depth = src ? mip_size(src->key.depth, level) : 1;
    if ((src && src->key.depth && (c->width != width || c->height != height)) ||
        !c->width || !c->height || c->width > width || c->height > height ||
        c->x > width - c->width || c->y > height - c->height || c->x % dim || c->y % dim ||
        (c->width % dim && c->x + c->width != width) ||
        (c->height % dim && c->y + c->height != height) ||
        c->offset % block || c->pitch % block || c->pitch < blocks(c->width, dim) * block ||
        c->offset + (size_t)(blocks(c->height, dim) * depth - 1) * c->pitch +
                blocks(c->width, dim) * block > buf->size)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (src) {
        if (src->packed11) {
            int rc = read_packed11(g, src, dst, c, preserve, dim, width, depth);
            if (rc != VK_NOT_READY)
                return rc;
        }
        CHECK(restore_texture11(g, c->src));
        missing = !(uploaded_mask(src, layer) & (1u << level));
    }
    VkImageMemoryBarrier image = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                                  .srcAccessMask = VK_ACCESS_SHADER_READ_BIT,
                                  .dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT,
                                  .oldLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
                                  .newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                                  .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                  .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                  .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, level, 1, layer, 1}};
    if (src) {
        CHECK(begin(g));
        end_draw(g);
        image.image = src->image;
        if (missing)
            CHECK(prepare_copy_source11(g, src, &(TextureCopy){.src_layer = layer, .layers = 1, .src_mip = level,
                                                               .levels = 1}, 1u << level));
        else
            vkCmdPipelineBarrier(g->cmd, g->adapter->shader_stages, VK_PIPELINE_STAGE_TRANSFER_BIT,
                                 0, 0, NULL, 0, NULL, 1, &image);
        src->referenced = g->batch;
    } else {
        CHECK(define_window(g));
        CHECK(prepare(g, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL));
        image.image = g->current->image;
    }
    while (preserve && is_held12(g, dst->referenced))
        CHECK(black_gpu_prior12(g, 1));
    if (preserve && buf->mapped != preserve)
        memcpy(buf->mapped, preserve, buf->size);
    VkBufferImageCopy copy = {.bufferOffset = (VkDeviceSize)dst->uniform_offset + c->offset,
                              .bufferRowLength = c->pitch / block * dim,
                              .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, level, layer, 1},
                              .imageOffset = {(int32_t)c->x, (int32_t)c->y, 0},
                              .imageExtent = {c->width, c->height, depth}};
    if (c->width == (src ? mip_size(src->width, level) : g->extent.width) &&
        c->height == (src ? mip_size(src->height, level) : g->extent.height))
        ++g->stats.frame.full_copies;
    vkCmdCopyImageToBuffer(g->cmd, image.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, buf->buffer, 1, &copy);
    VkBufferMemoryBarrier ready = {.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
                                   .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT,
                                   .dstAccessMask = VK_ACCESS_HOST_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT |
                                                    VK_ACCESS_TRANSFER_READ_BIT,
                                   .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                   .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
                                   .buffer = buf->buffer,
                                   .offset = dst->uniform_offset,
                                   .size = buf->size};
    image.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    image.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    image.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    image.newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         VK_PIPELINE_STAGE_HOST_BIT | VK_PIPELINE_STAGE_TRANSFER_BIT |
                             g->adapter->shader_stages,
                         0, 0, NULL, 1, &ready, src ? 1 : 0, src ? &image : NULL);
    dst->referenced = g->batch;
    dst->initialized = 1;
    return VK_SUCCESS;
}

// Reverse a staging copy without a host stall. Here level and XY address
// the destination, while offset and pitch locate the source buffer bytes.
int black_gpu_stage_uploads11(Gpu *g, uint32_t id, const StageCopy *c, uint32_t count) {
    struct Material *m = g->material;
    if (!m || !c || !count || count > TEXTURE_LEVELS11 || id >= m->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *dst = &m->objects[id];
    uint32_t block = dst->block_bytes;
    if (dst->key.kind != SAMPLED_TEXTURE || !block || !dst->levels ||
        c->level >= dst->levels * dst->key.layers || count > dst->levels - c->level % dst->levels)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t dim = sample_formats[dst->key.format].block.dim;
    int separate = 0;
    Pixels p[TEXTURE_LEVELS11];
    for (uint32_t i = 0; i < count; ++i) {
        const StageCopy *x = c + i;
        if (x->src >= m->count || x->level != c->level + i)
            return VK_ERROR_INITIALIZATION_FAILED;
        Resource *stage = &m->objects[x->src];
        if (stage->key.kind != STAGING_BUFFER || !stage->initialized || !stage->uniform.buffer ||
            !stage->uniform.mapped || x->offset >= stage->uniform.size || x->offset % 4 ||
            x->pitch > stage->uniform.size || x->offset % block || x->pitch % block)
            return VK_ERROR_INITIALIZATION_FAILED;
        // Validate all independent buffers before the first command. A
        // subresource region is allowed only for one non-volume mip.
        if (count > 1 || dst->key.depth) {
            uint32_t mip = x->level % dst->levels;
            if (x->x || x->y || x->width != mip_size(dst->width, mip) || x->height != mip_size(dst->height, mip))
                return VK_ERROR_INITIALIZATION_FAILED;
            size_t row = (size_t)blocks(x->width, dim) * block;
            size_t rows = (size_t)blocks(x->height, dim) * mip_size(dst->key.depth, mip);
            if (x->pitch < row || (rows - 1) * x->pitch + row > stage->uniform.size - x->offset)
                return VK_ERROR_INITIALIZATION_FAILED;
        }
        p[i] = (Pixels){.data = (const uint8_t *)stage->uniform.mapped + x->offset,
                        .size = stage->uniform.size - x->offset, .pitch = x->pitch};
        separate |= x->src != c->src;
    }
    if (separate) {
        for (uint32_t i = 0; i < count; ++i)
            CHECK(pixels_from11(g, id, c[i].level, 1, NULL, p + i, NULL, NORMAL_UPLOAD11, &m->objects[c[i].src]));
        return VK_SUCCESS;
    }
    uint32_t box[] = {c->x, c->y, c->width, c->height};
    return pixels_from11(g, id, c->level, count, count > 1 || dst->key.depth ? NULL : box,
                         p, NULL, NORMAL_UPLOAD11, &m->objects[c->src]);
}

int black_gpu_stage_upload11(Gpu *g, uint32_t id, const StageCopy *c) {
    return black_gpu_stage_uploads11(g, id, c, 1);
}

// One dispatch can produce records in multiple coherent buffers. Make all
// preceding shader and transfer writes on this queue visible to the host
// together. Completing the submission closes the batch, so later writes
// necessarily have a higher batch number.
static int resolve_storage11(Gpu *g, const Resource *r) {
    if (r->referenced <= g->material->host_batch11)
        return VK_SUCCESS;
    CHECK(begin(g));
    end_draw(g);
    VkMemoryBarrier ready = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                             .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT,
                             .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
    vkCmdPipelineBarrier(g->cmd, g->adapter->shader_stages | VK_PIPELINE_STAGE_TRANSFER_BIT,
                         VK_PIPELINE_STAGE_HOST_BIT, 0, 1, &ready, 0, NULL, 0, NULL);
    int target = 1;
#ifdef BLACK_DISPLAY
    target = !g->current->foreign;
#endif
    CHECK(black_gpu_submit12(g, target));
    CHECK(black_gpu_complete(g, 1));
    g->material->host_batch11 = g->batch;
    return VK_SUCCESS;
}

// The draw path needs the counts to check index/vertex ranges and apply
// base-instance emulation. Validate each record even on a repeated read.
int black_gpu_arguments11(Gpu *g, uint32_t id, uint32_t offset, uint32_t size, uint32_t *out) {
    if (!g || !g->material || id >= g->material->count || !out || (offset & 3) ||
        (size != 12 && size != 16 && size != 20))
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = &g->material->objects[id];
    if (r->key.kind != CONSTANT_BUFFER || r->key.format != 42 || !(r->key.storage & 0x80) || !r->initialized ||
        !r->uniform.mapped || (uint64_t)offset + size > r->uniform.size)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(resolve_storage11(g, r));
    memcpy(out, (uint8_t *)r->uniform.mapped + offset, size);
    return VK_SUCCESS;
}

int black_gpu_read_storage11(Gpu *g, uint32_t id, uint32_t offset, uint32_t size, uint8_t *out) {
    if (!g || !g->material || id >= g->material->count || !out || !size)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = &g->material->objects[id];
    if (r->key.kind != CONSTANT_BUFFER || !(r->key.storage & 0x80) || !r->initialized ||
        !r->uniform.mapped || (uint64_t)offset + size > r->key.width || r->key.width > r->uniform.size)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(resolve_storage11(g, r));
    memcpy(out, (uint8_t *)r->uniform.mapped + offset, size);
    return VK_SUCCESS;
}

int black_gpu_stage_read(Gpu *g, uint32_t id, uint8_t *dst, size_t size, int wait, int *pending) {
    struct Material *m = g->material;
    if (!m || id >= m->count || !dst || !pending)
        return VK_ERROR_INITIALIZATION_FAILED;
    Resource *r = &m->objects[id];
    if (!r->initialized || r->key.kind != STAGING_BUFFER || size != r->uniform.size)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (is_held12(g, r->referenced)) {
        while (is_held12(g, r->referenced))
            CHECK(black_gpu_prior12(g, wait));
    } else if (r->referenced == g->batch) {
        if (g->recording)
            CHECK(black_gpu_submit(g));
        *pending = g->pending;
        CHECK(black_gpu_complete(g, wait));
    }
    *pending = g->pending;
    // A placed readback is already visible at the program's address,
    // but only after the same fence and host barrier as a separate one.
    if (dst != r->uniform.mapped)
        memcpy(dst, r->uniform.mapped, size);
    return VK_SUCCESS;
}

static int material_layout(Gpu *g, const Binding *bindings, uint32_t count, LayoutKind kind,
                           DescriptorLayout **out) {
    int buffers = kind == DISPATCH_BUFFERS12;
    int linear = kind == DISPATCH_LINEAR12;
    int compute = kind == DISPATCH11 || kind == DISPATCH12 || buffers || linear;
    *out = NULL;
    if (!count)
        return VK_SUCCESS;
    if (!bindings || count > MAX_BINDINGS)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(material(g));
    struct Material *m = g->material;
    for (DescriptorLayout *cached = m->layouts; cached; cached = cached->next) {
        if (cached->slots != count || cached->kind != kind)
            continue;
        uint32_t i = 0;
        while (i < count && cached->bindings[i].binding == bindings[i].number &&
               cached->vectors[i] == bindings[i].vectors && cached->layers[i] == bindings[i].layers)
            ++i;
        if (i == count) {
            *out = cached;
            return VK_SUCCESS;
        }
    }
    DescriptorLayout pending = {.kind = kind, .slots = count};
    DescriptorLayout *set = &pending;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    static const VkShaderStageFlags stages[] = {
        VK_SHADER_STAGE_VERTEX_BIT, VK_SHADER_STAGE_FRAGMENT_BIT, 0,
        VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT, VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
    uint32_t totals[5][5] = {{0}}, descriptors[5] = {0};
    uint64_t seen[13] = {0}; // Five banks of 160 slots.
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t number = bindings[i].number;
        uint32_t stage = compute ? 0 : number / 160;
        uint32_t slot = compute ? number : number % 160;
        if (kind == DRAW11 && number > 320 && number < 328) {
            int buffer = bindings[i].layers == UINT32_MAX - 3;
            if (!g->adapter->pixel_store11 ||
                (set->pixel_store && !(buffer && set->pixel_buffers)) ||
                (!buffer && (!black_gpu_storage11(g) || bindings[i].vectors || bindings[i].layers != 1)))
                return VK_ERROR_FEATURE_NOT_PRESENT;
            set->pixel_buffers = buffer;
            if (!set->pixel_store || number - 320 < set->pixel_store)
                set->pixel_store = number - 320;
            stage = 1;
            slot = number - 160;
        }
        if ((stage > 1 && (kind != DRAW11 || stage < 3 || stage > 4 || !g->adapter->tessellation)) ||
            (slot >= 158 && !(slot >= 160 && slot < (kind == DISPATCH11 ? 224 : buffers ? 176 : 168))) ||
            bindings[i].vectors > limits->maxUniformBufferRange / 16)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        uint64_t bit = UINT64_C(1) << (number % 64);
        if (seen[number / 64] & bit)
            return VK_ERROR_INITIALIZATION_FAILED;
        seen[number / 64] |= bit;
        uint32_t type = slot < 128 ? 0 : slot < 144 ? 1 : slot < 158 ? 2 : 3;
        if (bindings[i].layers == CUBE_COMPARISON11 &&
            (kind != DRAW11 || stage != 1 || slot >= 128 || bindings[i].vectors))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (bindings[i].layers == COMPARISON11 &&
            ((kind != DISPATCH11 && (kind != DRAW11 || stage != 1)) || slot >= 144 || bindings[i].vectors))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (buffers) {
            if (slot < 128 || slot >= 160) {
                if (bindings[i].layers != UINT32_MAX - 3 || bindings[i].vectors > 512 ||
                    (slot >= 168 && bindings[i].vectors))
                    return VK_ERROR_FEATURE_NOT_PRESENT;
                type = 4;
            } else if (slot < 144 || bindings[i].layers || !bindings[i].vectors) {
                return VK_ERROR_FEATURE_NOT_PRESENT;
            }
        } else if (linear && slot == 160 &&
                   (bindings[i].layers == FLOAT_BUFFER12 || bindings[i].layers == SCATTER12)) {
            type = 4;
        } else if (bindings[i].layers == UINT32_MAX - 3) {
            if ((kind != DRAW12 && kind != DISPATCH12 && !linear &&
                 kind != DISPATCH11 && !(kind == DRAW11 && bindings[i].vectors)) ||
                (slot >= 128 && !(kind == DRAW11 && number > 320 && number < 328) &&
                 !(kind == DISPATCH11 && slot >= 160)) ||
                bindings[i].vectors > 512)
                return VK_ERROR_FEATURE_NOT_PRESENT;
            type = 4;
        } else if (compute && (slot < 128 || slot >= 160) && bindings[i].layers != 1 &&
                   bindings[i].layers != COMPARISON11 &&
                   !(kind == DISPATCH11 && slot < 128 && bindings[i].layers == UINT32_MAX) &&
                   (bindings[i].layers != UINT32_MAX - 1 || (kind != DISPATCH11 && slot >= 160))) {
            return VK_ERROR_FEATURE_NOT_PRESENT;
        }
        static const VkDescriptorType types[] = {
            VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, VK_DESCRIPTOR_TYPE_SAMPLER,
            VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE,
            VK_DESCRIPTOR_TYPE_STORAGE_BUFFER};
        ++totals[stage][type];
        ++descriptors[type];
        set->bindings[i] = (VkDescriptorSetLayoutBinding){
            .binding = number,
            .descriptorType = types[type],
            .descriptorCount = 1,
            .stageFlags = compute ? VK_SHADER_STAGE_COMPUTE_BIT :
                          stages[stage]};
        set->vectors[i] = bindings[i].vectors;
        set->layers[i] = bindings[i].layers;
    }
    for (unsigned stage = 0; stage < 5; ++stage)
        if (totals[stage][0] > limits->maxPerStageDescriptorSampledImages ||
            totals[stage][1] > limits->maxPerStageDescriptorSamplers ||
            totals[stage][2] > limits->maxPerStageDescriptorUniformBuffers ||
            totals[stage][3] > limits->maxPerStageDescriptorStorageImages ||
            totals[stage][4] > limits->maxPerStageDescriptorStorageBuffers ||
            totals[stage][0] + totals[stage][2] + totals[stage][3] + totals[stage][4] >
                limits->maxPerStageResources)
            return VK_ERROR_FEATURE_NOT_PRESENT;
    if (descriptors[0] > limits->maxDescriptorSetSampledImages ||
        descriptors[1] > limits->maxDescriptorSetSamplers ||
        descriptors[2] > limits->maxDescriptorSetUniformBuffers ||
        descriptors[3] > limits->maxDescriptorSetStorageImages ||
        descriptors[4] > limits->maxDescriptorSetStorageBuffers)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (kind == DRAW11)
        set->fragment_resources = totals[1][3] + totals[1][4];
    if ((kind == DISPATCH12 && !totals[0][3]) || (buffers && !totals[0][4]))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (kind == DRAW12 || kind == DISPATCH12 || buffers || linear ||
        (kind == DRAW11 && descriptors[2] <= limits->maxDescriptorSetUniformBuffersDynamic)) {
        set->dynamic_count = descriptors[2];
        if (set->dynamic_count > limits->maxDescriptorSetUniformBuffersDynamic)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        // Vulkan consumes dynamic offsets in binding-number order, regardless of declaration order.
        for (uint32_t i = 0; i < count; ++i) {
            if (set->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER)
                continue;
            set->bindings[i].descriptorType = VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC;
            for (uint32_t j = 0; j < count; ++j)
                if (bindings[j].number < bindings[i].number && bindings[j].number % 160 >= 144)
                    ++set->dynamic_index[i];
            set->dynamic_slots[set->dynamic_index[i]] = (uint8_t)i;
        }
    }
    VkDescriptorSetLayoutCreateInfo info = {.sType =
                                                VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                                            .bindingCount = count,
                                            .pBindings = set->bindings};
    DescriptorLayout *saved = malloc(sizeof(*saved));
    if (!saved)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkResult rc = vkCreateDescriptorSetLayout(g->device, &info, NULL, &set->layout);
    if (rc != VK_SUCCESS) {
        free(saved);
        return rc;
    }
    *saved = *set;
    saved->next = m->layouts;
    *out = m->layouts = saved;
    return VK_SUCCESS;
}

static int descriptor_pool(Gpu *g, DescriptorLayout *set) {
    VkDescriptorPoolSize sizes[5] = {0};
    uint32_t used = 0;
    for (uint32_t i = 0; i < set->slots; ++i) {
        uint32_t k = 0;
        while (k < used && sizes[k].type != set->bindings[i].descriptorType)
            ++k;
        if (k == used)
            sizes[used++].type = set->bindings[i].descriptorType;
        sizes[k].descriptorCount += SETS_PER_POOL;
    }
    size_t views = set->kind == DISPATCH_BUFFERS12 ? set->slots * SETS_PER_POOL : 0;
    Pool *p = calloc(1, sizeof(*p) + views * sizeof(*p->buffers12));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkDescriptorPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                                       .maxSets = SETS_PER_POOL,
                                       .poolSizeCount = used,
                                       .pPoolSizes = sizes};
    VkResult rc = vkCreateDescriptorPool(g->device, &info, NULL, &p->handle);
    if (rc != VK_SUCCESS) {
        free(p);
        return rc;
    }
    p->next = set->pools;
    set->pools = p;
    return VK_SUCCESS;
}

static int allocate_descriptor(Gpu *g, DescriptorLayout *set, unsigned pools, Descriptors **out) {
    if (!set->pools || set->pools->used == SETS_PER_POOL) {
        if (pools == 64)
            return VK_ERROR_TOO_MANY_OBJECTS;
        CHECK(descriptor_pool(g, set));
    }
    Pool *pool = set->pools;
    Descriptors *entry = &pool->entries[pool->used];
    VkDescriptorSetAllocateInfo info = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                                        .descriptorPool = pool->handle,
                                        .descriptorSetCount = 1,
                                        .pSetLayouts = &set->layout};
    CHECK(vkAllocateDescriptorSets(g->device, &info, &entry->set));
    ++pool->used;
    *out = entry;
    return VK_SUCCESS;
}

static int raw_view_ready(const struct Material *m, const Resource *r) {
    if (r->key.kind != RAW_ALIAS || r->source >= m->count)
        return 0;
    const Resource *page = &m->objects[r->source];
    return page->key.kind == CONSTANT_BUFFER && page->key.storage && page->initialized &&
           page->uniform.buffer && r->raw.bytes && !(r->raw.bytes % 4) &&
           (size_t)r->raw.offset + r->raw.bytes <= page->uniform.size;
}

static uint32_t descriptor_bucket(const uint32_t *ids, uint32_t count) {
    uint32_t hash = 0;
    for (uint32_t i = 0; i < count; ++i)
        hash = (hash ^ ids[i]) * 0x9e3779b9u;
    return hash >> 24;
}

static int geometry_range11(Gpu *g, uint32_t id, uint32_t bind, VkDescriptorBufferInfo *out);

static uint32_t storage_bind11(const DescriptorLayout *set, uint32_t i) {
    uint32_t slot = set->bindings[i].binding;
    int writable = set->kind == DISPATCH11 ? slot >= 160 : slot > 320 && slot < 328;
    return writable ? 0x80 : 8;
}

// The bytes behind a D3D11 raw or structured view. `vectors` is the element size
// the shader declares, in words, or zero for a raw view.
static int storage_range11(Gpu *g, const DescriptorLayout *set, uint32_t i, const Resource *r,
                           VkDescriptorBufferInfo *out) {
    uint32_t bind = storage_bind11(set, i);
    if (r->key.kind == GEOMETRY_ALIAS11) {
        if (set->vectors[i] || !geometry_range11(g, r->source, bind, out))
            return 0;
        out->offset += r->raw.offset;
        out->range = r->raw.bytes;
        return 1;
    }
    // An indirect record has a single R32_UINT backing for byte offsets
    // and scalar word indices. All other views require the declared stride.
    int matches = r->key.format == 42 ? set->vectors[i] <= 1 : r->key.layers == set->vectors[i] * 4;
    if (r->key.kind != CONSTANT_BUFFER || !(r->key.storage & bind) || !r->initialized ||
        !r->uniform.buffer || !matches || !r->uniform.size)
        return 0;
    *out = (VkDescriptorBufferInfo){r->uniform.buffer, 0, r->uniform.size};
    return 1;
}

// A descriptor hit only raises its batch. Once a pool is full, its last
// observed minimum remains a lower bound, even as more draws use its sets.
static Descriptors *oldest_descriptor(const Gpu *g, const DescriptorLayout *set, unsigned *pools) {
    *pools = 0;
    if (set->pools && !set->pools->next && set->pools->used < SETS_PER_POOL) {
        // Fill the first pool before recycling any of its entries.
        *pools = 1;
        return NULL;
    }
    // Exclude the uninterrupted run of busy batches. An older batch
    // across a gap can still be in flight, so check each candidate.
    uint64_t limit = g->batch && (g->recording || g->pending) ? g->batch : UINT64_MAX;
    for (unsigned i = g->held12; i && g->held_batch12[i - 1] + 1 == limit; --i)
        --limit;
    Descriptors *entry = NULL;
    for (Pool *p = set->pools; p; p = p->next) {
        ++*pools;
        if (p->oldest >= limit)
            continue;
        uint64_t oldest = UINT64_MAX;
        for (uint32_t i = 0; i < p->used; ++i) {
            Descriptors *cached = &p->entries[i];
            if (cached->batch < oldest)
                oldest = cached->batch;
            if (cached->batch < limit && !in_flight(g, cached->batch)) {
                entry = cached;
                limit = cached->batch;
            }
        }
        if (p->used == SETS_PER_POOL)
            p->oldest = oldest;
    }
    return entry;
}

static int write_set(Gpu *g, DescriptorLayout *set, const uint32_t *ids, uint32_t count,
                     const VkDescriptorBufferInfo *linear, Descriptors **out) {
    struct Material *m = g->material;
    if (!set || !set->layout || !ids || count != set->slots)
        return VK_ERROR_INITIALIZATION_FAILED;
    if ((linear != NULL) != (set->kind == DISPATCH_LINEAR12))
        return VK_ERROR_INITIALIZATION_FAILED;
    size_t bytes = count * sizeof(*ids);
    uint64_t newest = 0;
    for (uint32_t i = 0; i < count; ++i) {
        if (linear && set->bindings[i].binding == 160)
            continue;
        if (ids[i] >= m->count || !m->objects[ids[i]].serial)
            return VK_ERROR_INITIALIZATION_FAILED;
        if (m->objects[ids[i]].packed11 || m->objects[ids[i]].pending_image11)
            CHECK(linear ? restore_texture11(g, ids[i]) : restore_group11(g, ids, count));
        if (m->objects[ids[i]].serial > newest)
            newest = m->objects[ids[i]].serial;
        if (!set->dynamic_count && m->objects[ids[i]].offset_serial > newest)
            newest = m->objects[ids[i]].offset_serial;
    }
    if (!linear && set == m->active && m->bound && m->bound->serial >= newest &&
        !memcmp(m->bound->ids, ids, bytes)) {
        *out = m->bound;
        return VK_SUCCESS;
    }
    uint32_t bucket = linear ? 0 : descriptor_bucket(ids, count);
    for (Descriptors *cached = linear ? NULL : set->buckets[bucket]; cached; cached = cached->next) {
        // An ID may now name a newer object than the one written into this set.
        if (cached->serial >= newest && !memcmp(cached->ids, ids, bytes)) {
            *out = cached;
            return VK_SUCCESS;
        }
    }
    unsigned pools;
    Descriptors *entry = oldest_descriptor(g, set, &pools);
    if (set->kind == DISPATCH11 || set->kind == DISPATCH12 || set->pixel_store) {
        for (uint32_t i = 0; i < count; ++i) {
            if (set->pixel_buffers && set->bindings[i].binding > 320 && set->bindings[i].binding < 328) {
                for (uint32_t j = 0; j < count; ++j)
                    if (j != i && ids[i] == ids[j])
                        return VK_ERROR_INITIALIZATION_FAILED;
            }
            if (set->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
                continue;
            const Resource *r = &m->objects[ids[i]];
            for (uint32_t j = 0; j < count; ++j) {
                const Resource *other = &m->objects[ids[j]];
                // One surface can expose both UNORM and sRGB through distinct D3D12 view IDs.
                int alias = set->kind == DISPATCH12 ? r->image == other->image
                                                    : r->source == other->source;
                if (i != j && alias && (r->range.mask & other->range.mask))
                    return VK_ERROR_INITIALIZATION_FAILED;
            }
        }
    }
    if (!entry)
        CHECK(allocate_descriptor(g, set, pools, &entry));
    VkWriteDescriptorSet writes[MAX_BINDINGS];
    VkDescriptorImageInfo images[MAX_BINDINGS];
    VkDescriptorBufferInfo buffers[MAX_BINDINGS];
    uint64_t sampled_depth11 = 0, rgba11 = 0;
    for (uint32_t i = 0; i < count; ++i) {
        VkDescriptorType ty = set->bindings[i].descriptorType;
        writes[i] = (VkWriteDescriptorSet){.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
                                           .dstSet = entry->set,
                                           .dstBinding = set->bindings[i].binding,
                                           .descriptorCount = 1,
                                           .descriptorType = ty};
        if (linear && set->bindings[i].binding == 160) {
            writes[i].pBufferInfo = linear;
            continue;
        }
        Resource *r = &m->objects[ids[i]];
        if (ty == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER || ty == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC) {
            size_t range = set->vectors[i] * 16;
            if (r->key.kind != CONSTANT_BUFFER || !r->uniform.buffer || !range)
                return VK_ERROR_INITIALIZATION_FAILED;
            if (set->kind == DRAW11) {
                if (r->key.storage)
                    return VK_ERROR_INITIALIZATION_FAILED;
                if (!r->initialized) {
                    memset(r->uniform.mapped, 0, r->key.width);
                    r->initialized = 1;
                }
                if (range > r->uniform.size) {
                    int rc = resize_uniform11(g, r, range, range, 1);
                    if (retry_material11(g, rc)) {
                        CHECK(black_gpu_prior12(g, 1));
                        rc = resize_uniform11(g, r, range, range, 1);
                    }
                    CHECK(rc);
                    for (uint32_t j = 0; j < i; ++j)
                        if (ids[j] == ids[i])
                            buffers[j] = (VkDescriptorBufferInfo){r->uniform.buffer, 0, buffers[j].range};
                }
            } else if (!r->initialized || range > r->uniform.size) {
                return VK_ERROR_INITIALIZATION_FAILED;
            }
            buffers[i] = (VkDescriptorBufferInfo){r->uniform.buffer,
                ty == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER ? r->uniform_offset : 0, range};
            writes[i].pBufferInfo = &buffers[i];
        } else if (ty == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER &&
                   (set->kind == DRAW11 || set->kind == DISPATCH11)) {
            if (!storage_range11(g, set, i, r, &buffers[i]))
                return VK_ERROR_INITIALIZATION_FAILED;
            writes[i].pBufferInfo = &buffers[i];
        } else if (ty == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER) {
            if (!raw_view_ready(m, r))
                return VK_ERROR_INITIALIZATION_FAILED;
            const HostBuffer *page = &m->objects[r->source].uniform;
            buffers[i] = (VkDescriptorBufferInfo){page->buffer, r->raw.offset, r->raw.bytes};
            writes[i].pBufferInfo = &buffers[i];
        } else {
            if ((ty == VK_DESCRIPTOR_TYPE_SAMPLER && (!r->sampler ||
                 ((r->key.filter & 0x80) != 0) != (set->layers[i] == COMPARISON11))) ||
                (ty == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE && !storage_view(m, r, set->layers[i])) ||
                (ty == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && !texture_view_ready(m, r, set->layers[i])))
                return VK_ERROR_INITIALIZATION_FAILED;
            // An atomic image uses OpImageTexelPointer with a concrete R32ui format.
            if (set->kind == DISPATCH11 && ty == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE &&
                set->vectors[i] == 3) {
                VkFormatProperties props;
                black_format_properties(g->physical, r->format, &props);
                if (r->format != VK_FORMAT_R32_UINT ||
                    !(props.optimalTilingFeatures & VK_FORMAT_FEATURE_STORAGE_IMAGE_ATOMIC_BIT))
                    return VK_ERROR_FEATURE_NOT_PRESENT;
            }
            VkImageLayout layout = ty == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE
                ? VK_IMAGE_LAYOUT_GENERAL : VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
            int depth11 = (set->kind == DRAW11 || set->kind == DISPATCH11) &&
                          ty == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && m->objects[r->source].key.kind == DEPTH_STENCIL;
            if (depth11 || (ty == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && r->format == VK_FORMAT_D32_SFLOAT)) {
                layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL;
                if (depth11)
                    sampled_depth11 |= UINT64_C(1) << i;
                // Vulkan's linear filter feature check applies only to non-comparison samplers.
                // D3D11 shaders sample depth next to unrelated linear samplers, and the
                // layout does not say which pairs they use, so those draws go through.
                if (!depth11 && set->layers[i] != COMPARISON11 && set->layers[i] != CUBE_COMPARISON11 &&
                    !g->adapter->depth_linear12) {
                    for (uint32_t j = 0; j < count; ++j)
                        if (set->bindings[j].descriptorType == VK_DESCRIPTOR_TYPE_SAMPLER &&
                            (set->bindings[i].stageFlags & set->bindings[j].stageFlags) &&
                            m->objects[ids[j]].key.filter &&
                            !(m->objects[ids[j]].key.filter & 0x80))
                            return VK_ERROR_FEATURE_NOT_PRESENT;
                }
            }
            if (set->kind == DRAW11 && ty == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && rgba_view11(r->format))
                rgba11 |= UINT64_C(1) << i;
            images[i] = (VkDescriptorImageInfo){r->sampler, r->view, layout};
            writes[i].pImageInfo = &images[i];
        }
    }
    ++g->draw_epoch;
    vkUpdateDescriptorSets(g->device, count, writes, 0, NULL);
    // Heap12 views have no material ID or generation. Do not cache their descriptors.
    if (linear) {
        *out = entry;
        return VK_SUCCESS;
    }
    if (entry->serial) {
        Descriptors **old = &set->buckets[descriptor_bucket(entry->ids, count)];
        while (*old != entry)
            old = &(*old)->next;
        *old = entry->next;
    }
    entry->next = set->buckets[bucket];
    set->buckets[bucket] = entry;
    memcpy(entry->ids, ids, bytes);
    entry->sampled_depth11 = sampled_depth11;
    entry->rgba11 = rgba11;
    entry->serial = m->serial;
    *out = entry;
    return VK_SUCCESS;
}

static int descriptor_set(Gpu *g, DescriptorLayout *set, const uint32_t *ids, uint32_t count,
                          Descriptors **out) {
    return write_set(g, set, ids, count, NULL, out);
}

int black_gpu_bind(Gpu *g, const uint32_t *ids, uint32_t count) {
    struct Material *m = g->material;
    if (!m)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(descriptor_set(g, m->active, ids, count, &m->bound));
    m->renamed11 = m->replaced11 = 0;
    m->dirty = 1;
    return VK_SUCCESS;
}

static uint32_t prepare_storage11(Gpu *g, const DescriptorLayout *layout, const uint32_t *ids,
                                  VkPipelineStageFlags stage, VkImageMemoryBarrier *write) {
    VkImageMemoryBarrier clear[MAX_BINDINGS];
    uint32_t writes = 0, clears = 0;
    for (uint32_t i = 0; i < layout->slots; ++i) {
        Resource *view = &g->material->objects[ids[i]];
        view->referenced = g->batch;
        if (view->key.kind == MIP_ALIAS)
            g->material->objects[view->source].referenced = g->batch;
        if (layout->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
            continue;
        Resource *image = &g->material->objects[view->source];
        touch11(image);
        uint32_t mask = view->range.mask;
        int fresh = !(image->initialized & mask);
        VkImageMemoryBarrier barrier = copy_transition(image, 0, 1, __builtin_ctz(mask), 1, 1, fresh);
        if (fresh) {
            // A shader need not cover every texel of a newly allocated or recycled mip.
            clear[clears++] = barrier;
            barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
            barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
            mark_uploaded(image, 0, 1, mask);
        } else {
            barrier.srcAccessMask |= VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_TRANSFER_WRITE_BIT;
        }
        barrier.newLayout = VK_IMAGE_LAYOUT_GENERAL;
        barrier.dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT;
        write[writes++] = barrier;
    }
    VkPipelineStageFlags stages = g->adapter->shader_stages | VK_PIPELINE_STAGE_TRANSFER_BIT;
    if (clears) {
        VkClearColorValue zero = {0};
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 0, NULL, clears, clear);
        for (uint32_t i = 0; i < clears; ++i)
            vkCmdClearColorImage(g->cmd, clear[i].image, clear[i].newLayout, &zero,
                                 1, &clear[i].subresourceRange);
    }
    if (writes)
        vkCmdPipelineBarrier(g->cmd, stages, stage,
                             0, 0, NULL, 0, NULL, writes, write);
    return writes;
}

static void finish_storage11(Gpu *g, VkPipelineStageFlags stage, VkImageMemoryBarrier *write,
                             uint32_t writes) {
    VkPipelineStageFlags stages = g->adapter->shader_stages | VK_PIPELINE_STAGE_TRANSFER_BIT;
    for (uint32_t i = 0; i < writes; ++i) {
        write[i].srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT;
        write[i].dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_TRANSFER_READ_BIT;
        write[i].oldLayout = VK_IMAGE_LAYOUT_GENERAL;
        write[i].newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    }
    if (writes)
        vkCmdPipelineBarrier(g->cmd, stage, stages,
                             0, 0, NULL, 0, NULL, writes, write);
}
