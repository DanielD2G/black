#pragma once
#include "cache12.h"

typedef struct { uint32_t extent[3], ones; } ClearGrid12;

// DXIL modules separate indexed heaps from root bindings. Rust links slots across
// stages, and keeps the D3D register and root-parameter mapping alongside it.
typedef struct {
    const uint32_t *words;
    size_t bytes;
    uint32_t stage;
    ClearGrid12 grid;
    // What black_prepare_module12 made of it, until a pipeline takes it.
    struct Stored12 *packed;
    VkShaderModule shader;
} Module12;

typedef struct {
    uint32_t stage, kind, space, reg, binding, count, heap, type, stride;
} Slot12;

typedef struct {
    uint32_t formats[8], count, depth_format, samples, topology, points;
    uint32_t writes[8], depth, stencil, cull, ccw, depth_clamp;
    int32_t bias;
    float slope;
    // States of the general converter. All are zero in an ordinary pipeline.
    uint32_t wire;
    float bias_clamp;
    uint32_t hidden_samples, coverage, restart, logic;
} Graphics12;

// Bytes of push constants that a pipeline can use for the starts of its views.
// A slot that finds no room binds only aligned views, and refused_buffer12 names
// the others.
enum { MAX_SKEWS12 = 256, FIRST_SKEW12 = 16, SKEW_SPEC12 = 12 };

// The attachments a variant was compiled for. From PARTIAL12 on, a draw binds
// less than its pipeline declares.
enum Targets12 { GAME12, DISPLAY12, JOINED12, PARTIAL12, TARGETS12 = PARTIAL12 + 4 };
enum { NO_DEPTH12 = 1 << 8, READ_DEPTH12 = 1 << 9, READ_STENCIL12 = 1 << 10 };

typedef struct {
    // The colors that are missing in the low bits, NO_DEPTH12, and the planes
    // that a view only reads.
    uint32_t absent, primary;
    TileLayout targets;
    VkRenderPass pass;
} Partial12;

enum { SWAPS12 = 16 };

// The sets written for a layout, and the pools that they come from.
typedef struct {
    struct DescriptorBatch12 *batches;
    struct SetCache12 *cache;
} Sets12;

// What the device knows of the descriptors of a pipeline. Pipelines with equal slots
// share one, and a game has far fewer of these than pipelines. What one of them
// wrote into a set serves the others, and a change of pipeline leaves it bound.
typedef struct Layout12 {
    struct Layout12 *next;
    VkPipelineLayout handle;
    VkDescriptorSetLayout sets[SETS12];
    Sets12 fixed; // of the first set
    unsigned active_sets;
    int resident, resident_writes, shader_writes, raster;
    VkShaderStageFlags push_stages, start_stages, skew_stages;
    uint32_t start_base, start_bytes;
    uint32_t push_bytes, skew_base, skew_bytes, move_count;
    uint32_t outputs; // The descriptors that count as outputs of a pixel shader.
    uint32_t count;
    // The rest has one for each slot.
    uint32_t *capacity;
    // For each buffer whose view can start between two aligned offsets: the
    // place of its start among the pushed bytes, plus one, the words in an
    // element of the shader's array, and the bits of an offset that say so.
    uint16_t *skew_at;
    uint8_t *skew_unit, *skew_mask;
    // Position of each constant buffer among the dynamic offsets, plus one.
    uint8_t *moves;
    Slot12 slots[];
} Layout12;

// A game can create tens of thousands, and most of them never draw.
typedef struct Pipeline12 {
    struct Pipeline12 *next, *same_index;
    Gpu *gpu;
    Layout12 *layout; // None in one that only clears.
    Sets12 indexed;   // The second set, unless the heaps have it.
    VkDescriptorSet retained;
    VkRenderPass pass, presentation_pass;
    // The game's own attachments, those of the display, and the game's next
    // to a depth image that this pipeline ignores.
    TileLayout targets, presentation, joined;
    Partial12 *partial; // With room for all of them, because workers read it.
    ClearGrid12 grid; // Texels cleared by each group, or zero extent for a general shader.
    uint32_t touched; // The attachments that its draws need, see TileDevice.
    uint8_t stage_count, attributes, partials;
    uint8_t stages[5]; // As Module12 numbers them.
    uint8_t caps[5];   // How many capabilities each one has, all of them behind attrs.
    uint8_t wave;      // Its workgroups need the size of subgroup that the shader names.
    uint8_t moved;     // Some view did not start where the device wants it.
    VkShaderModule modules[5];
    const Stored12 *stored[5]; // instead of the modules
    const Stored12 *lod_source[5];
    Graphics12 graphics;
    Variant *variants;
    struct Job12 *first; // Made with the pipeline.
    _Atomic(VkPipeline) shader_library[2][TARGETS12]; // the second adds the starts of the views
    struct Pipeline12 **swaps; // The same job with each shader under test, if there are any.
    uint8_t digest[32];
    Attribute attrs[];
} Pipeline12;

static uint16_t *caps12(const Pipeline12 *p) { return (uint16_t *)&p->attrs[p->attributes]; }

// A failure repeats on every frame. The first one of a pipeline for each reason
// and slot is worth its details, and later ones only their number each time it
// doubles. Returns that number, or UINT32_MAX if there is no room for another reason.
static uint32_t count_reason12(uint32_t pipeline, const char *reason, uint32_t slot, int add) {
    enum { FAILURES = 1024 };
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    static struct {
        const char *reason;
        uint32_t pipeline, slot, count;
    } seen[FAILURES];
    uint32_t count = UINT32_MAX;
    uint32_t hash = pipeline ^ slot * 0x9e3779b9u;
    for (const char *c = reason; *c; ++c)
        hash = (hash ^ (uint8_t)*c) * 16777619u;
    pthread_mutex_lock(&lock);
    for (uint32_t i = 0; i < FAILURES; ++i) {
        __typeof__(seen[0]) *f = &seen[(hash + i) % FAILURES];
        if (f->reason && (f->pipeline != pipeline || f->slot != slot || strcmp(f->reason, reason)))
            continue;
        if (add && !f->reason) {
            f->reason = reason;
            f->pipeline = pipeline;
            f->slot = slot;
        }
        count = f->count += add;
        break;
    }
    pthread_mutex_unlock(&lock);
    return count;
}

static uint32_t count_failure12(const Pipeline12 *p, const char *reason, uint32_t slot, int add) {
    uint32_t pipeline = 0;
    if (p)
        memcpy(&pipeline, p->digest, sizeof(pipeline));
    return count_reason12(pipeline, reason, slot, add);
}

// True for a failure whose details nobody has seen. Does not count it.
static int new_failure12(const Pipeline12 *p, const char *reason) {
    return !count_failure12(p, reason, UINT32_MAX, 0);
}

static int doubled12(uint32_t count) { return count > 1 && !(count & (count - 1)); }

// Keep only scalar pipeline metadata. Workers and later binds must never
// dereference the original SPIR-V or guest descriptor after PSO creation.
static int pipeline_failure12(const Pipeline12 *p, const char *where, int rc) {
    const Graphics12 *r = &p->graphics;
    const uint32_t count = count_failure12(p, where, UINT32_MAX, 1);
    if (doubled12(count))
        fprintf(stderr, "compat vk12 %s rc=%d count=%u digest=%02x%02x%02x%02x\n", where, rc, count,
                p->digest[0], p->digest[1], p->digest[2], p->digest[3]);
    if (count != 1)
        return rc;
    fprintf(stderr, "compat vk12 %s rc=%d colors=%u depth=%u samples=%u topology=%u patch=%u "
            "z=%x stencil=%x cull=%u ccw=%u clamp=%u bias=%d slope=%g attributes=%u slots=%u "
            "digest=%02x%02x%02x%02x\n",
            where, rc, r->count, r->depth_format, r->samples, r->topology, r->points,
            r->depth, r->stencil, r->cull, r->ccw, r->depth_clamp, r->bias, r->slope,
            p->attributes, p->layout ? p->layout->count : 0, p->digest[0], p->digest[1], p->digest[2], p->digest[3]);
    for (uint32_t i = 0; i < r->count && i < 8; ++i)
        fprintf(stderr, "compat vk12 rt=%u dxgi=%u vk=%u blend=%x\n", i, r->formats[i],
                attachment_format12(p->gpu->adapter, r->formats[i]), r->writes[i]);
    for (uint32_t i = 0; i < p->attributes; ++i) {
        const Attribute *a = &p->attrs[i];
        fprintf(stderr, "compat vk12 attribute=%u slot=%u offset=%u format=%u rate=%u\n",
                a->location, a->slot, a->offset, a->format, a->rate);
    }
    const uint16_t *caps = caps12(p);
    for (uint32_t i = 0; i < p->stage_count; caps += p->caps[i++]) {
        char line[256];
        unsigned n = 0;
        for (uint32_t j = 0; j < p->caps[i]; ++j) {
            if (n > sizeof(line) - 12) {
                fprintf(stderr, "compat vk12 stage=%u capabilities=%s\n", p->stages[i], line);
                n = 0;
            }
            n += snprintf(line + n, sizeof(line) - n, "%s%u", n ? "," : "", caps[j]);
        }
        if (n)
            fprintf(stderr, "compat vk12 stage=%u capabilities=%s\n", p->stages[i], line);
    }
    return rc;
}

#include "compiler12.h"

static void free_sets12(Gpu *g, Sets12 *s);

static void free_layout12(Gpu *g, Layout12 *l) {
    free_sets12(g, &l->fixed);
    vkDestroyPipelineLayout(g->device, l->handle, NULL);
    // The heaps have the other two.
    for (unsigned i = 0; i < (l->resident ? 1 : SETS12); ++i)
        vkDestroyDescriptorSetLayout(g->device, l->sets[i], NULL);
    free(l);
}

static void release_pipeline12(Pipeline12 *p) {
    VkDevice device = p->gpu->device;
    free_sets12(p->gpu, &p->indexed);
    while (p->variants) {
        Variant *v = p->variants;
        p->variants = v->next;
        free_variant_pipeline12(p->gpu, v);
        free(v);
    }
    if (p->stage_count)
        for (unsigned i = 0; i < 2 * TARGETS12; ++i)
            vkDestroyPipeline(device, atomic_load(&p->shader_library[i / TARGETS12][i % TARGETS12]), NULL);
    for (uint32_t i = 0; i < p->stage_count; ++i)
        vkDestroyShaderModule(device, p->modules[i], NULL);
    vkDestroyRenderPass(device, p->pass, NULL);
    vkDestroyRenderPass(device, p->presentation_pass, NULL);
    for (unsigned i = 0; i < p->partials; ++i)
        vkDestroyRenderPass(device, p->partial[i].pass, NULL);
    free(p->partial);
    free(p->swaps);
    free(p);
}

static void free_pipelines12(Gpu *g) {
    stop_compiler12(g);
    while (g->pipelines12) {
        Pipeline12 *p = g->pipelines12;
        g->pipelines12 = p->next;
        release_pipeline12(p);
    }
    for (unsigned i = 0; i < LAYOUT_BUCKETS12; ++i)
        while (g->layouts12[i]) {
            Layout12 *l = g->layouts12[i];
            g->layouts12[i] = l->next;
            free_layout12(g, l);
        }
    memset(g->pipeline_index12, 0, sizeof(g->pipeline_index12));
    memset(g->clear_passes12, 0, sizeof(g->clear_passes12));
    free_store12(g);
    save_cache12(g);
    vkDestroyPipelineCache(g->device, g->cache12, NULL);
}

static const VkShaderStageFlagBits stage12[] = {
    VK_SHADER_STAGE_FRAGMENT_BIT, VK_SHADER_STAGE_VERTEX_BIT, VK_SHADER_STAGE_GEOMETRY_BIT,
    VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT, VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT,
    VK_SHADER_STAGE_COMPUTE_BIT};

enum { MAX_SLOTS12 = 256 };

static unsigned set_index12(const Slot12 *slot) {
    // The second set contains the indexed arrays and their page maps.
    if (slot->heap == 3 || slot->heap == 4 || slot->heap == 6)
        return 2; // root words or the shared heap set, outside either set
    return slot->count == UINT32_MAX || slot->heap == 2;
}

// The shader sees the same uniform buffer. Only the offset moves to the bind
// command, so a set does not change with every slice of an upload page.
static VkDescriptorType layout_type12(const Layout12 *l, uint32_t binding) {
    return l->moves[binding] ? VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC : l->slots[binding].type;
}

// Texel buffers share their sampled/storage image budgets. Both per-stage
// and whole-layout limits include fixed bindings and the sparse lookup maps.
static uint32_t descriptor_class12(uint32_t type) {
    if (type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER)
        return VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE;
    if (type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER)
        return VK_DESCRIPTOR_TYPE_STORAGE_IMAGE;
    return type;
}

static uint32_t indexed_capacity12(const Gpu *g, const Layout12 *p, const Slot12 *slot) {
    const VkPhysicalDeviceDescriptorIndexingProperties *l = &g->indexed_limits12;
    const uint32_t type = descriptor_class12(slot->type);
    uint32_t stage, total;
    switch (type) {
#define BUDGET(t, suffix) case VK_DESCRIPTOR_TYPE_##t: \
    stage = l->maxPerStageDescriptorUpdateAfterBind##suffix; \
    total = l->maxDescriptorSetUpdateAfterBind##suffix; break
        BUDGET(SAMPLER, Samplers);
        BUDGET(SAMPLED_IMAGE, SampledImages);
        BUDGET(STORAGE_IMAGE, StorageImages);
        BUDGET(UNIFORM_BUFFER, UniformBuffers);
        BUDGET(STORAGE_BUFFER, StorageBuffers);
#undef BUDGET
        default: return 0;
    }
    uint32_t resources = l->maxPerStageUpdateAfterBindResources;
    uint32_t pooled = l->maxUpdateAfterBindDescriptorsInAllPools;
    uint32_t all = 0, group = 0, visible = 0, shared = 0;
    for (uint32_t i = 0; i < p->count; ++i) {
        const Slot12 *s = &p->slots[i];
        if (s->heap == 3)
            continue;
        int same = s->stage == slot->stage;
        int kind = descriptor_class12(s->type) == type;
        if (s->count == UINT32_MAX) {
            ++all;
            group += kind;
            visible += same;
            shared += same && kind;
        } else {
            uint32_t n = s->count;
            if (set_index12(s)) pooled = pooled > n ? pooled - n : 0;
            if (kind) total = total > n ? total - n : 0;
            if (same) resources = resources > n ? resources - n : 0;
            if (same && kind) stage = stage > n ? stage - n : 0;
        }
    }
    uint32_t capacity = type == VK_DESCRIPTOR_TYPE_SAMPLER ? 2048 : 65536;
    if (capacity > total / group) capacity = total / group;
    if (capacity > stage / shared) capacity = stage / shared;
    if (capacity > resources / visible) capacity = resources / visible;
    if (capacity > pooled / all) capacity = pooled / all;
    return capacity;
}

// The ordinary limits omit update-after-bind sets. Update-after-bind limits
// include the entire layout, even fixed bindings in earlier sets.
static int descriptors_fit12(const Gpu *g, Layout12 *p, unsigned indexed) {
    const VkPhysicalDeviceLimits *l = &g->adapter->limits;
    const VkPhysicalDeviceDescriptorIndexingProperties *u = &g->indexed_limits12;
    uint64_t total[8] = {0}, stage[6][8] = {{0}}, resources[6] = {0};
    uint64_t outputs = 0;
    for (uint32_t i = 0; i < p->count; ++i) {
        const Slot12 *s = &p->slots[i];
        if (set_index12(s) > indexed)
            continue;
        uint32_t kind = descriptor_class12(s->type);
        if (kind > VK_DESCRIPTOR_TYPE_STORAGE_BUFFER || s->stage >= 6)
            return 0;
        uint64_t n = p->capacity[i];
        // Combined fragment output counts resources used by the shader.
        // Unbound holes in a partially bound heap are not storage outputs.
        if (!s->stage && s->count != UINT32_MAX &&
            (kind == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE || kind == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER))
            outputs += n;
        total[kind] += n;
        stage[s->stage][kind] += n;
        if (kind != VK_DESCRIPTOR_TYPE_SAMPLER)
            resources[s->stage] += n;
    }
    for (unsigned i = 0; i < 6; ++i) {
        if (resources[i] > (indexed ? u->maxPerStageUpdateAfterBindResources : l->maxPerStageResources))
            return 0;
#define FITS(type, name) \
    if (total[VK_DESCRIPTOR_TYPE_##type] > (indexed ? u->maxDescriptorSetUpdateAfterBind##name : \
                                                    l->maxDescriptorSet##name) || \
        stage[i][VK_DESCRIPTOR_TYPE_##type] > (indexed ? u->maxPerStageDescriptorUpdateAfterBind##name : \
                                                        l->maxPerStageDescriptor##name)) return 0
        FITS(SAMPLER, Samplers);
        FITS(SAMPLED_IMAGE, SampledImages);
        FITS(STORAGE_IMAGE, StorageImages);
        FITS(UNIFORM_BUFFER, UniformBuffers);
        FITS(STORAGE_BUFFER, StorageBuffers);
#undef FITS
    }
    p->outputs = outputs > UINT32_MAX ? UINT32_MAX : (uint32_t)outputs;
    return outputs <= l->maxFragmentCombinedOutputResources;
}

static int resident_layout12(Gpu *g, unsigned side, VkDescriptorSetLayout *out);

static int fill_layout12(Gpu *g, Layout12 *p) {
    VkDescriptorSetLayoutBinding bindings[MAX_SLOTS12];
    VkDescriptorBindingFlags flags[MAX_SLOTS12] = {0};
    uint32_t sets = 0;
    for (uint32_t i = 0; i < p->count; ++i) {
        const Slot12 *s = &p->slots[i];
        if (s->stage > 5 || s->binding != i || !s->count || s->type > VK_DESCRIPTOR_TYPE_STORAGE_BUFFER)
            return VK_ERROR_INITIALIZATION_FAILED;
        if (s->heap == 5) {
            const uint32_t at = s->stride & 65535, unit = s->stride >> 16;
            if (s->count > MAX_SKEWS12 || at > MAX_SKEWS12 - s->count || !unit || unit > 4)
                return VK_ERROR_INITIALIZATION_FAILED;
            p->skew_at[i] = (uint16_t)(at + 1);
            p->skew_unit[i] = (uint8_t)unit;
            const VkPhysicalDeviceLimits *l = &g->adapter->limits; // At most 256 in Vulkan.
            const VkDeviceSize storage = l->minStorageBufferOffsetAlignment, texel = l->minTexelBufferOffsetAlignment;
            p->skew_mask[i] = (uint8_t)((storage > texel ? storage : texel) - 1);
            p->skew_stages |= stage12[s->stage];
            if (p->skew_bytes < at + s->count)
                p->skew_bytes = (at + s->count + 3) & ~3u;
        }
        if (s->count == UINT32_MAX &&
            (!g->indexing12.runtimeDescriptorArray || !g->indexing12.descriptorBindingPartiallyBound))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        p->shader_writes |= s->kind == 1 || s->kind == 4;
        if (s->heap == 6) {
            if (s->stride >= MAX_SKEWS12 / 4)
                return VK_ERROR_INITIALIZATION_FAILED;
            p->start_stages |= stage12[s->stage];
            if (p->start_bytes < 4 * (s->stride + 1))
                p->start_bytes = 4 * (s->stride + 1);
        }
        if (s->heap == 4 || s->heap == 6) {
            p->resident = 1;
            p->resident_writes |= s->kind == 1 || s->kind == 4;
            continue;
        }
        if (s->heap == 3) {
            uint32_t offset = s->stride & 255, bytes = s->stride >> 8;
            if (offset != p->push_bytes || !bytes || bytes > 128 - offset || (bytes & 15) ||
                s->type != VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER || s->count != 1)
                return VK_ERROR_INITIALIZATION_FAILED;
            p->push_stages |= stage12[s->stage];
            p->push_bytes += bytes;
            continue;
        }
        if (g->lasting_sets12 && !set_index12(s) && s->type == VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER &&
            s->count == 1 && p->move_count < MAX_DYNAMIC12)
            p->moves[i] = ++p->move_count;
        if (sets <= set_index12(s))
            sets = set_index12(s) + 1;
    }
    if (p->resident)
        sets = SETS12;
    if (sets > g->adapter->limits.maxBoundDescriptorSets ||
        p->push_bytes > g->adapter->limits.maxPushConstantsSize)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    for (unsigned index = 0; index < sets; ++index) {
        uint32_t count = 0;
        if (index && p->resident) {
            CHECK(resident_layout12(g, index - 1, &p->sets[index]));
            continue;
        }
        for (uint32_t i = 0; i < p->count; ++i) {
            const Slot12 *s = &p->slots[i];
            if (set_index12(s) != index)
                continue;
            flags[count] = s->count == UINT32_MAX ? VK_DESCRIPTOR_BINDING_PARTIALLY_BOUND_BIT : 0;
            p->capacity[i] = s->count == UINT32_MAX ? indexed_capacity12(g, p, s) : s->count;
            if (!p->capacity[i])
                return VK_ERROR_FEATURE_NOT_PRESENT;
            bindings[count++] = (VkDescriptorSetLayoutBinding){
                .binding = i, .descriptorType = layout_type12(p, i), .descriptorCount = p->capacity[i],
                .stageFlags = stage12[s->stage]};
        }
        if (!descriptors_fit12(g, p, index))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        VkDescriptorSetLayoutBindingFlagsCreateInfo ext = {
            .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO,
            .bindingCount = count, .pBindingFlags = flags};
        VkDescriptorSetLayoutCreateInfo set = {
            .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
            .pNext = index ? &ext : NULL,
            .flags = index ? VK_DESCRIPTOR_SET_LAYOUT_CREATE_UPDATE_AFTER_BIND_POOL_BIT : 0,
            .bindingCount = count, .pBindings = bindings};
        CHECK(vkCreateDescriptorSetLayout(g->device, &set, NULL, &p->sets[index]));
        if (count)
            p->active_sets |= 1u << index;
    }
    VkPushConstantRange push = {.stageFlags = p->push_stages, .size = p->push_bytes};
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
        .setLayoutCount = sets, .pSetLayouts = p->sets};
    if (!push.size && p->raster)
        push = (VkPushConstantRange){.stageFlags = VK_SHADER_STAGE_FRAGMENT_BIT, .size = 4};
    if (push.size) {
        layout.pushConstantRangeCount = 1;
        layout.pPushConstantRanges = &push;
    }
    VkPushConstantRange ranges[sizeof(stage12) / sizeof(stage12[0])];
    if (p->start_bytes || p->skew_bytes) {
        // Give each stage only the bytes that it reads, in the one range that it can have.
        p->start_base = p->push_bytes > FIRST_SKEW12 ? p->push_bytes : FIRST_SKEW12;
        p->skew_base = p->start_base + p->start_bytes;
        const uint32_t end = p->skew_base + p->skew_bytes;
        if (end > g->adapter->limits.maxPushConstantsSize)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        layout.pushConstantRangeCount = 0;
        layout.pPushConstantRanges = ranges;
        for (unsigned i = 0; i < sizeof(stage12) / sizeof(stage12[0]); ++i) {
            const int roots = push.size && (push.stageFlags & stage12[i]), skews = !!(p->skew_stages & stage12[i]);
            const int starts = !!(p->start_stages & stage12[i]);
            const uint32_t from = roots ? 0 : starts ? p->start_base : p->skew_base;
            const uint32_t to = skews ? end : starts ? p->skew_base : push.size;
            if (roots || starts || skews)
                ranges[layout.pushConstantRangeCount++] = (VkPushConstantRange){stage12[i], from, to - from};
        }
        // A stage reading both ends also overlaps the table starts.
        p->start_stages |= push.stageFlags & p->skew_stages;
    }
    return vkCreatePipelineLayout(g->device, &layout, NULL, &p->handle);
}

// Finds the layout of these slots, or makes it. The device keeps it until the end.
static int find_layout12(Gpu *g, const Slot12 *slots, uint32_t n, int raster, Layout12 **out) {
    uint64_t hash = mix12(UINT64_C(0xcbf29ce484222325), &raster, sizeof(raster));
    for (uint32_t i = 0; i < n * (sizeof(*slots) / sizeof(uint32_t)); ++i)
        hash = (hash ^ ((const uint32_t *)slots)[i]) * UINT64_C(0x100000001b3);
    Layout12 **bucket = &g->layouts12[(hash ^ hash >> 32) % LAYOUT_BUCKETS12];
    for (Layout12 *l = *bucket; l; l = l->next)
        if (l->count == n && l->raster == raster && (!n || !memcmp(l->slots, slots, n * sizeof(*slots)))) {
            *out = l;
            return VK_SUCCESS;
        }
    Layout12 *l = calloc(1, sizeof(*l) + n * (sizeof(*slots) + sizeof(*l->capacity) + sizeof(*l->skew_at) + 3));
    if (!l)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    l->raster = raster;
    l->count = n;
    if (n)
        memcpy(l->slots, slots, n * sizeof(*slots));
    l->capacity = (uint32_t *)&l->slots[n];
    l->skew_at = (uint16_t *)(l->capacity + n);
    l->skew_unit = (uint8_t *)(l->skew_at + n);
    l->skew_mask = l->skew_unit + n;
    l->moves = l->skew_mask + n;
    int rc = fill_layout12(g, l);
    if (rc) {
        free_layout12(g, l);
        return rc;
    }
    l->next = *bucket;
    *bucket = *out = l;
    return VK_SUCCESS;
}

static int create_targets12(Gpu *g, const Graphics12 *r, TileLayout *targets, VkRenderPass *out) {
    *targets = (TileLayout){.count = r->count, .samples = r->samples,
                              .depth_layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL};
    VkAttachmentDescription attachments[9] = {0};
    VkAttachmentReference refs[9];
    uint32_t n = r->count + !!r->depth_format, used = 0;
    const VkPhysicalDeviceLimits *l = &g->adapter->limits;
    if (r->count > 8 || r->count > l->maxColorAttachments || r->count > l->maxFragmentOutputAttachments ||
        r->points > l->maxTessellationPatchSize ||
        (r->count && !(r->samples & l->framebufferColorSampleCounts)) ||
        (r->depth_format && !(r->samples & l->framebufferDepthSampleCounts)) ||
        !r->samples || r->samples > 64 || (r->samples & (r->samples - 1)) ||
        (r->wire && !g->wireframe12) ||
        (r->writes[0] >> 28 && !g->dual_source12) || (r->bias_clamp != 0 && !g->bias_clamp11) ||
        (r->restart && !g->tiles.topology))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    for (uint32_t i = 0; i < n; ++i) {
        int depth = i == r->count;
        VkFormat format = attachment_format12(g->adapter, depth ? r->depth_format : r->formats[i]);
        VkImageLayout layout = depth ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL
                                     : VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        refs[i] = (VkAttachmentReference){VK_ATTACHMENT_UNUSED, layout};
        if (!depth && !r->formats[i])
            continue;
        if (format == VK_FORMAT_UNDEFINED)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        VkFormatProperties props;
        black_format_properties(g->physical, format, &props);
        if (!(props.optimalTilingFeatures & (depth ? VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT
                                                 : VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT)))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (!depth && !(props.optimalTilingFeatures & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT)) {
            uint32_t packed[8];
            unpack_blend12(r->writes[i], packed);
            if (packed[0])
                return VK_ERROR_FORMAT_NOT_SUPPORTED;
        }
        if (depth)
            targets->depth = format;
        else
            targets->formats[i] = format;
        refs[i].attachment = used;
        attachments[used++] = (VkAttachmentDescription){
            .format = format, .samples = r->samples, .loadOp = VK_ATTACHMENT_LOAD_OP_LOAD,
            .storeOp = VK_ATTACHMENT_STORE_OP_STORE, .stencilLoadOp = VK_ATTACHMENT_LOAD_OP_LOAD,
            .stencilStoreOp = VK_ATTACHMENT_STORE_OP_STORE, .initialLayout = layout, .finalLayout = layout};
    }
    if (g->tiles.begin)
        return VK_SUCCESS;
    VkSubpassDescription sub = {.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
        .colorAttachmentCount = r->count, .pColorAttachments = refs,
        .pDepthStencilAttachment = r->depth_format ? &refs[r->count] : NULL};
    VkRenderPassCreateInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
        .attachmentCount = used, .pAttachments = attachments, .subpassCount = 1, .pSubpasses = &sub};
    return create_draw_pass(g->device, &g->stats, &pass, out);
}

static int render_pass12(Pipeline12 *p) {
    return create_targets12(p->gpu, &p->graphics, &p->targets, &p->pass);
}

// DXGI exposes logical RGBA components in both UNORM layouts. The display
// exports RGBA8 even for BGRA chains. Specialize only the primary attachment
// and leave real BGRA textures and their original pipeline untouched.
static uint32_t display_format12(const Gpu *g, uint32_t logical) {
    if (logical == 87 && g->target_format == VK_FORMAT_R8G8B8A8_UNORM)
        return 28;
    if (logical == 28 && g->target_format == VK_FORMAT_B8G8R8A8_UNORM)
        return 87;
    return logical;
}

static int presentation_targets12(Pipeline12 *p, uint32_t format) {
    if (p->presentation.samples)
        return p->presentation.formats[0] == p->gpu->target_format ? VK_SUCCESS : VK_ERROR_FORMAT_NOT_SUPPORTED;
    Graphics12 physical = p->graphics;
    physical.formats[0] = format;
    TileLayout targets;
    CHECK(create_targets12(p->gpu, &physical, &targets, &p->presentation_pass));
    p->presentation = targets;
    return VK_SUCCESS;
}

// Draws write nothing to a target that is not bound, and pass a depth test
// without a depth view. A pass has to match its pipelines, so those draws get
// their own.
static int partial_targets12(Pipeline12 *p, uint32_t absent, uint32_t primary, enum Targets12 *kind) {
    unsigned i = 0;
    while (i < p->partials && (p->partial[i].absent != absent || p->partial[i].primary != primary))
        ++i;
    *kind = PARTIAL12 + i;
    if (i < p->partials)
        return VK_SUCCESS;
    if (i == TARGETS12 - PARTIAL12)
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (!p->partial && !(p->partial = calloc(TARGETS12 - PARTIAL12, sizeof(*p->partial))))
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    Graphics12 bound = p->graphics;
    bound.formats[0] = primary;
    for (uint32_t j = 0; j < bound.count; ++j)
        if (absent & (1u << j))
            bound.formats[j] = 0;
    if (absent & NO_DEPTH12)
        bound.depth_format = 0;
    Partial12 *t = &p->partial[i];
    CHECK(create_targets12(p->gpu, &bound, &t->targets, &t->pass));
    t->absent = absent;
    t->primary = primary;
    ++p->partials;
    return VK_SUCCESS;
}

static uint32_t absent_targets12(const Pipeline12 *p, enum Targets12 kind) {
    return kind >= PARTIAL12 ? p->partial[kind - PARTIAL12].absent : 0;
}

static uint32_t written_depth12(uint32_t depth, uint32_t absent) {
    return absent & READ_DEPTH12 ? depth & ~16u : depth;
}

// Without its three operations on each face, the test stays and writes nothing.
static uint32_t written_stencil12(uint32_t stencil, uint32_t absent) {
    return absent & READ_STENCIL12 ? stencil & ~0x1ff1ffu : stencil;
}

static VkRenderPass pipeline_pass12(const Pipeline12 *p, enum Targets12 kind) {
    return kind >= PARTIAL12 ? p->partial[kind - PARTIAL12].pass :
           kind == DISPLAY12 ? p->presentation_pass : p->pass;
}

static const TileLayout *pipeline_targets12(const Pipeline12 *p, enum Targets12 kind) {
    return kind >= PARTIAL12 ? &p->partial[kind - PARTIAL12].targets :
           kind == JOINED12 ? &p->joined : kind == DISPLAY12 ? &p->presentation : &p->targets;
}

// A device that takes strides with the buffers needs one pipeline for all of
// them, but not for those whose elements overlap.
static int takes_strides12(const Variant *v, const Stream *streams, uint32_t limit) {
    for (uint32_t mask = v->slots; mask; mask &= mask - 1) {
        uint32_t slot = __builtin_ctz(mask), stride = streams[slot].stride;
        if (stride > limit || (stride && stride < v->widths[slot]))
            return 0;
    }
    return 1;
}

static int graphics_variant12(Pipeline12 *p, const Stream *streams, Variant *v) {
    Gpu *g = p->gpu;
    for (uint32_t i = 0; i < p->attributes; ++i) {
        Attribute a = p->attrs[i];
        uint32_t slot = a.slot;
        VkFormat format = dxgi_format12(a.format);
        if (!format)
            format = vertex_format(a.format).vk;
        const VkPhysicalDeviceLimits *l = &g->adapter->limits;
        if (slot >= STREAMS || !format || a.location >= 32 || a.offset >= 2048 ||
            slot >= l->maxVertexInputBindings || a.location >= l->maxVertexInputAttributes ||
            a.offset > l->maxVertexInputAttributeOffset ||
            !black_gpu_input_rate(g, a.rate))
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (!streams) {
            VkFormatProperties props;
            black_format_properties(g->physical, format, &props);
            if (!(props.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT))
                return VK_ERROR_FORMAT_NOT_SUPPORTED;
        }
        uint32_t bytes = a.format < FORMAT_COUNT12 ? surface_formats12[a.format].bytes : 0;
        if (!bytes || a.offset > 2048 - bytes)
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (v->widths[slot] < a.offset + bytes)
            v->widths[slot] = a.offset + bytes;
        if (v->slots & (1u << slot)) {
            if (v->rates[slot] != a.rate)
                return VK_ERROR_INITIALIZATION_FAILED;
            continue;
        }
        v->slots |= 1u << slot;
        v->rates[slot] = a.rate;
        if (a.rate)
            v->instance_slots |= 1u << slot;
        if (!native_rate(g, a.rate))
            v->manual_slots |= 1u << slot;
    }
    v->loose = g->loose_strides12 && g->tiles.vertices && p->stored[0] && v->slots &&
               (!streams || takes_strides12(v, streams, g->adapter->limits.maxVertexInputBindingStride));
    for (uint32_t mask = v->loose ? 0 : v->slots; mask; mask &= mask - 1) {
        uint32_t slot = __builtin_ctz(mask);
        uint32_t stride = streams ? streams[slot].stride : (v->widths[slot] + 3) & ~3u;
        if (stride > g->adapter->limits.maxVertexInputBindingStride)
            return VK_ERROR_INITIALIZATION_FAILED;
#ifdef __APPLE__
        // Metal rejects elements that overlap the next one.
        if (stride && stride < v->widths[slot])
            return VK_ERROR_INITIALIZATION_FAILED;
#endif
        v->strides[slot] = stride;
    }
    const uint32_t absent = absent_targets12(p, ((Job12 *)v)->targets);
    if (!(absent & NO_DEPTH12)) {
        v->stencil = written_stencil12(p->graphics.stencil, absent);
        v->depth = written_depth12(p->graphics.depth, absent);
    }
    return submit_variant12(p, v);
}

// Whether draws use the variant that takes views from anywhere for aligned ones
// too. Which of them a draw has is not known when the pipeline is made, and the
// first draw would wait for the other variant.
static int any_views12(const Pipeline12 *p) {
    return p->gpu->any_views12 && p->stored[0] && p->layout->skew_bytes;
}

// Turns on the sums that move each access past the start of its view.
static const VkSpecializationInfo *skew_info12(const Job12 *job) {
    static const uint32_t mask = 255;
    static const VkSpecializationMapEntry entry = {SKEW_SPEC12, 0, sizeof(mask)};
    static const VkSpecializationInfo info = {1, &entry, sizeof(mask), &mask};
    return job->skewed ? &info : NULL;
}

static VkPipelineShaderStageCreateInfo stage_info12(const Job12 *job, uint32_t i, VkShaderModule module) {
    const Pipeline12 *p = job->owner;
    return (VkPipelineShaderStageCreateInfo){.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
        .pNext = p->wave ? &p->gpu->waves12.size : NULL, .stage = stage12[p->stages[i]], .module = module,
        .pName = "main", .pSpecializationInfo = skew_info12(job)};
}

static int compile_graphics12(Pipeline12 *p, Variant *v, const VkShaderModule *modules, VkPipelineCache cold) {
    Gpu *g = p->gpu;
    const Job12 *job = (const Job12 *)v;
    VkPipelineShaderStageCreateInfo stages[5];
    for (uint32_t i = 0; i < p->stage_count; ++i)
        stages[i] = stage_info12(job, i, modules[i]);
    const Graphics12 *r = &p->graphics;
    VkVertexInputBindingDescription buffers[STREAMS];
    VkVertexInputAttributeDescription attrs[32];
    VkVertexInputBindingDivisorDescriptionEXT divisors[STREAMS];
    uint32_t n = 0, steps = 0;
    for (uint32_t i = 0; i < p->attributes; ++i) {
        Attribute a = p->attrs[i];
        VkFormat format = dxgi_format12(a.format);
        // Only shader locations are visible to the program. Pack the used
        // slots in increasing order so bind_geometry can send them together.
        const uint32_t binding = __builtin_popcount(v->slots & ((1u << a.slot) - 1));
        attrs[i] = (VkVertexInputAttributeDescription){
            a.location, binding, format ? format : vertex_format(a.format).vk, a.offset};
    }
    for (uint32_t mask = v->slots; mask; mask &= mask - 1) {
        uint32_t slot = __builtin_ctz(mask), rate = v->rates[slot];
        int manual = !!(v->manual_slots & (1u << slot));
        if (rate > 1 && !manual)
            divisors[steps++] = (VkVertexInputBindingDivisorDescriptionEXT){
                n, rate == UINT32_MAX ? 0 : rate};
        buffers[n] = (VkVertexInputBindingDescription){
            n, manual ? 0 : v->strides[slot], rate ? VK_VERTEX_INPUT_RATE_INSTANCE : VK_VERTEX_INPUT_RATE_VERTEX};
        ++n;
    }
    VkPipelineVertexInputDivisorStateCreateInfoEXT step = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_DIVISOR_STATE_CREATE_INFO_EXT,
        .vertexBindingDivisorCount = steps, .pVertexBindingDivisors = divisors};
    VkPipelineVertexInputStateCreateInfo vi = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO, .pNext = steps ? &step : NULL,
        .vertexBindingDescriptionCount = n, .pVertexBindingDescriptions = buffers,
        .vertexAttributeDescriptionCount = p->attributes, .pVertexAttributeDescriptions = attrs};
    VkPipelineTessellationStateCreateInfo tess = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_TESSELLATION_STATE_CREATE_INFO, .patchControlPoints = r->points};
    VkPipelineInputAssemblyStateCreateInfo ia = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
        .topology = r->points ? VK_PRIMITIVE_TOPOLOGY_PATCH_LIST :
                    r->topology == 1 ? VK_PRIMITIVE_TOPOLOGY_POINT_LIST :
                    r->topology == 2 ? VK_PRIMITIVE_TOPOLOGY_LINE_LIST : VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
    // Each draw selects a list or a strip. Only a strip can restart.
    if (r->restart && !r->points && r->topology != 1) {
        ia.topology = r->topology == 2 ? VK_PRIMITIVE_TOPOLOGY_LINE_STRIP : VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP;
        ia.primitiveRestartEnable = VK_TRUE;
    }
    VkPipelineViewportStateCreateInfo vp = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO, .viewportCount = 1, .scissorCount = 1};
    VkPipelineRasterizationStateCreateInfo rs = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
        .depthClampEnable = r->depth_clamp, .polygonMode = r->wire ? VK_POLYGON_MODE_LINE : VK_POLYGON_MODE_FILL,
        .cullMode = r->cull, .frontFace = r->ccw ? VK_FRONT_FACE_COUNTER_CLOCKWISE : VK_FRONT_FACE_CLOCKWISE,
        .depthBiasEnable = r->bias || r->slope != 0, .depthBiasConstantFactor = (float)r->bias,
        .depthBiasClamp = r->bias_clamp, .depthBiasSlopeFactor = r->slope, .lineWidth = 1};
    const VkSampleMask samples = ~r->hidden_samples;
    VkPipelineMultisampleStateCreateInfo ms = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO, .rasterizationSamples = r->samples,
        .pSampleMask = r->hidden_samples ? &samples : NULL, .alphaToCoverageEnable = !!r->coverage};
    VkPipelineDepthStencilStateCreateInfo ds = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO,
        .depthTestEnable = v->depth > 1, .depthWriteEnable = !!(v->depth & 16),
        .depthCompareOp = v->depth > 1 ? (VkCompareOp)((v->depth & 15) - 2) : VK_COMPARE_OP_ALWAYS,
        .stencilTestEnable = !!v->stencil, .front = stencil_face(v->stencil), .back = stencil_face(v->stencil >> 12)};
    const enum Targets12 kind = job->targets;
    const TileLayout *targets = pipeline_targets12(p, kind);
    VkPipelineColorBlendAttachmentState writes[8] = {0};
    for (uint32_t j = 0; j < r->count; ++j) {
        uint32_t packed[8];
        if (!targets->formats[j])
            continue;
        unpack_blend12(r->writes[j], packed);
        writes[j].colorWriteMask = packed[7];
        if (packed[0]) {
            blend_attachment(&writes[j], packed);
            v->dynamic_blend |= constant_blend(packed);
        }
        color_channels12(&writes[j], r->formats[j]);
    }
    VkPipelineColorBlendStateCreateInfo blend = {
        .sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
        .logicOpEnable = g->logic12 && r->logic,
        .logicOp = r->logic ? (VkLogicOp)(r->logic - 1) : VK_LOGIC_OP_COPY,
        .attachmentCount = r->count, .pAttachments = writes};
    VkDynamicState states[16] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR,
        VK_DYNAMIC_STATE_STENCIL_COMPARE_MASK, VK_DYNAMIC_STATE_STENCIL_WRITE_MASK, VK_DYNAMIC_STATE_STENCIL_REFERENCE};
    uint32_t dynamic_count = v->stencil ? 5 : 2;
    if (v->dynamic_blend)
        states[dynamic_count++] = VK_DYNAMIC_STATE_BLEND_CONSTANTS;
    if (g->tiles.topology && !r->points)
        states[dynamic_count++] = VK_DYNAMIC_STATE_PRIMITIVE_TOPOLOGY_EXT;
    if (v->loose)
        states[dynamic_count++] = VK_DYNAMIC_STATE_VERTEX_INPUT_BINDING_STRIDE_EXT;
    v->sticky11 = g->prime11.sticky_stencil && v->stencil;
    dynamic_count += prime_states11(g, v, states + dynamic_count);
    VkPipelineDynamicStateCreateInfo dynamic = {.sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
        .dynamicStateCount = dynamic_count, .pDynamicStates = states};
    VkPipelineRenderingCreateInfoKHR rendering = tile_pipeline(targets);
    VkGraphicsPipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
        .pNext = g->tiles.begin ? &rendering : NULL,
        .stageCount = p->stage_count, .pStages = stages, .pVertexInputState = &vi, .pInputAssemblyState = &ia,
        .pTessellationState = r->points ? &tess : NULL, .pViewportState = &vp, .pRasterizationState = &rs,
        .pMultisampleState = &ms, .pDepthStencilState = &ds, .pColorBlendState = &blend,
        .pDynamicState = &dynamic, .layout = p->layout->handle, .renderPass = pipeline_pass12(p, kind)};
    report_executable12(g, p->digest, NULL, &info);
    if (p->stored[0]) {
        v->link = NULL;
        return vkCreateGraphicsPipelines(g->device, cold, 1, &info, NULL, &v->pipeline);
    }
    return graphics_executable12(g, v, &info, &p->shader_library[job->skewed][kind]);
}

// Invocations before the rasterizer have no guaranteed neighbouring active lanes.
// On adapters without wave operations in their stage, evaluate them with only the
// current lane active. Never change fragment helper or workgroup semantics.
static int lone_module12(Gpu *g, VkShaderStageFlagBits stage, const VkShaderModuleCreateInfo *info,
                         VkShaderModule *out) {
    const size_t n = info->codeSize / sizeof(*info->pCode);
    const VkSubgroupFeatureFlags used = lane_operations12(info->pCode, n);
    if (!used || (stage_subgroups(g, stage) & used) == used)
        return create_shader_module(g, info, out);
    uint32_t *code = malloc(info->codeSize);
    if (!code)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    VkShaderModuleCreateInfo lowered = *info;
    lowered.pCode = code;
    lowered.codeSize = lone_lane12(info->pCode, n, code) * sizeof(*code);
    // The driver may still run what cannot be lowered.
    int rc = create_shader_module(g, lowered.codeSize ? &lowered : info, out);
    free(code);
    return rc;
}

int black_gpu_int6412(const Gpu *g) {
    return g && g->int64_enabled;
}

static int stage_module12(Gpu *g, const Module12 *m, VkShaderModule *out) {
    VkShaderModuleCreateInfo code = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
        .codeSize = m->bytes, .pCode = m->words};
    static const VkShaderStageFlagBits early[] = {[1] = VK_SHADER_STAGE_VERTEX_BIT,
        [2] = VK_SHADER_STAGE_GEOMETRY_BIT, [3] = VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,
        [4] = VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
    return !m->stage ? pixel_module(g, &code, out) :
           m->stage < 5 ? lone_module12(g, early[m->stage], &code, out) : (int)create_shader_module(g, &code, out);
}

// Modules of a cold pipeline live only while a worker compiles it.
static int compile_cold12(Job12 *job) {
    Pipeline12 *p = job->owner;
    Gpu *g = p->gpu;
    VkShaderModule modules[5];
    int rc = VK_SUCCESS;
    uint32_t n = 0;
    for (; n < p->stage_count && !rc; ++n) {
        uint32_t *words = load_module12(p->stored[n]);
        if (!words) {
            rc = VK_ERROR_OUT_OF_HOST_MEMORY;
            break;
        }
        const Module12 module = {.words = words, .bytes = p->stored[n]->words * sizeof(*words),
                                 .stage = p->stages[n]};
        rc = stage_module12(g, &module, &modules[n]);
        free(words);
        if (rc)
            break;
    }
    uint64_t key[2];
    int known = 0;
    cold_key12(job, key);
    Shard12 *shard = rc ? NULL : acquire_cold12(g, key, &known);
    if (!rc && p->targets.samples) {
        rc = compile_graphics12(p, &job->variant, modules, shard->cache);
    } else if (!rc) {
        VkComputePipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
            .stage = stage_info12(job, 0, modules[0]), .layout = p->layout->handle};
        report_executable12(g, p->digest, &info, NULL);
        rc = vkCreateComputePipelines(g->device, shard->cache, 1, &info, NULL, &job->variant.pipeline);
    }
    if (shard)
        release_cold12(g, shard, !rc && !known ? key : NULL);
    for (uint32_t i = 0; i < n; ++i)
        vkDestroyShaderModule(g->device, modules[i], NULL);
    return rc;
}

static int supports_module12(const Gpu *g, const Module12 *m) {
    return m->stage <= 5 && (m->stage != 5 || compute_local_size(g, m->words, m->bytes)) &&
           (m->stage != 2 || g->geometry12) && ((m->stage != 3 && m->stage != 4) || g->adapter->tessellation);
}

// Does the part of a pipeline that takes longer the larger its shader is. It
// needs nothing that changes, so any thread can do it beside the one that has
// the device. If the pipeline needs the other form in the end, or this fails,
// it makes its own.
void black_prepare_module12(Gpu *g, Module12 *m) {
    if (!supports_module12(g, m))
        return;
    if (atomic_load_explicit(&g->pipeline_count12, memory_order_relaxed) >= g->keep_pipelines12)
        m->packed = pack_module12(m->words, m->bytes);
    else if (stage_module12(g, m, &m->shader))
        m->shader = VK_NULL_HANDLE;
}

// Frees what no pipeline took.
void black_discard_module12(Gpu *g, Module12 *m) {
    free(m->packed);
    vkDestroyShaderModule(g->device, m->shader, NULL);
    m->packed = NULL;
    m->shader = VK_NULL_HANDLE;
}

static int build_pipeline12(Pipeline12 *p, Module12 *modules, uint32_t count, const Slot12 *slots, uint32_t n) {
    Gpu *g = p->gpu;
    const int past = g->pipeline_count12 >= g->keep_pipelines12;
    if (past && !g->compiler12) {
        if (!g->cache12)
            memcpy(g->cache_seed12, p->digest, sizeof(g->cache_seed12));
        start_compiler12(g);
    }
    const int cold = past && g->compiler12 && g->compiler12->count;
    int keep_lod = 0;
    for (uint32_t i = 0; !cold && !g->view_min_lod12 && i < n; ++i)
        keep_lod |= slots[i].type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE;
    CHECK(find_layout12(g, slots, n, !g->layer_output && p->graphics.topology, &p->layout));
    if (p->layout->outputs + p->graphics.count > g->adapter->limits.maxFragmentCombinedOutputResources)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    for (uint32_t i = 0; i < count; ++i) {
        Module12 *m = &modules[i];
        if (!supports_module12(g, m))
            return VK_ERROR_FEATURE_NOT_PRESENT;
        if (keep_lod) {
            p->lod_source[i] = store_module12(g, m->packed ? m->packed : pack_module12(m->words, m->bytes));
            m->packed = NULL;
            if (!p->lod_source[i])
                return VK_ERROR_OUT_OF_HOST_MEMORY;
        }
        if (cold) {
            p->stored[i] = store_module12(g, m->packed ? m->packed : pack_module12(m->words, m->bytes));
            m->packed = NULL;
            if (!p->stored[i])
                return VK_ERROR_OUT_OF_HOST_MEMORY;
        } else if (m->shader) {
            p->modules[i] = m->shader;
            m->shader = VK_NULL_HANDLE;
        } else {
            CHECK(stage_module12(g, m, &p->modules[i]));
        }
        p->wave = m->stage == 5 && names_wave12(g->waves12.size.requiredSubgroupSize, g->waves12.groups, m->words,
                                                m->bytes / sizeof(*m->words));
    }
    Variant *v = p->variants = calloc(1, sizeof(Job12));
    if (!v)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    p->first = (Job12 *)v;
    if (modules[0].stage == 5)
        return submit_variant12(p, v);
    CHECK(render_pass12(p));
    ((Job12 *)v)->skewed = any_views12(p);
    return graphics_variant12(p, NULL, v);
}

#include <sys/stat.h>

// BLACK_SHADER_DUMP_DIR=DIR writes each new PSO's SPIR-V, for diagnostics,
// as DIR/<digest>-<stage>.spv. BLACK_SHADER_DUMP_ONLY=HEX,HEX... keeps the
// PSOs whose digest starts with one of those eight digits.
static void dump_modules12(const Module12 *modules, uint32_t count, const uint8_t digest[32]) {
    const char *dir = getenv("BLACK_SHADER_DUMP_DIR");
    if (!dir || !*dir)
        return;
    const char *only = getenv("BLACK_SHADER_DUMP_ONLY");
    char name[9];
    snprintf(name, sizeof(name), "%02x%02x%02x%02x", digest[0], digest[1], digest[2], digest[3]);
    if (only && *only && !strstr(only, name))
        return;
    mkdir(dir, 0700);
    for (uint32_t i = 0; i < count; ++i) {
        char path[512];
        snprintf(path, sizeof(path), "%s/%02x%02x%02x%02x-%u.spv", dir, digest[0], digest[1], digest[2],
                 digest[3], modules[i].stage);
        FILE *f = fopen(path, "wb");
        if (!f)
            continue;
        fwrite(modules[i].words, 1, modules[i].bytes, f);
        fclose(f);
    }
}

int black_pipeline12(Gpu *g, Module12 *modules, uint32_t count, const Slot12 *slots,
                     uint32_t n, const Graphics12 *graphics, const Attribute *attrs, uint32_t na,
                     const uint8_t digest[32], Pipeline12 **out);

// For a device without image-view MinLOD, the same pipeline can need a
// different sampler for each image a shader reads with it.
size_t black_lod_source12(const Pipeline12 *p, uint32_t i, uint32_t *words, uint32_t *stage) {
    if (i >= p->stage_count || p->gpu->view_min_lod12)
        return 0;
    const Stored12 *s = p->stored[i] ? p->stored[i] : p->lod_source[i];
    if (!s)
        return 0;
    *stage = p->stages[i];
    if (words)
        unpack_words12(words, s->data, s->words);
    return s->words;
}

uint32_t black_lod_slots12(const Pipeline12 *p) { return p->layout->count; }

int black_lod_variant12(Pipeline12 *p, Module12 *modules, const uint32_t *samplers, uint32_t count,
                        const uint8_t key[32], Pipeline12 **out) {
    Slot12 slots[MAX_SLOTS12];
    uint32_t n = p->layout->count;
    if (count > MAX_SLOTS12 - n)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    memcpy(slots, p->layout->slots, n * sizeof(*slots));
    for (uint32_t i = 0; i < count; ++i) {
        if (samplers[i] >= n || slots[samplers[i]].type != VK_DESCRIPTOR_TYPE_SAMPLER)
            return VK_ERROR_INITIALIZATION_FAILED;
        slots[n + i] = slots[samplers[i]];
        slots[n + i].binding = n + i;
        slots[n + i].heap = 0;
        slots[n + i].count = 1;
    }
    uint8_t digest[32];
    for (unsigned i = 0; i < sizeof(digest); ++i)
        digest[i] = p->digest[i] ^ key[i];
    return black_pipeline12(p->gpu, modules, p->stage_count, slots, n + count, &p->graphics, p->attrs,
                            p->attributes, digest, out);
}

// BLACK_SHADER_SWAP_DIR=DIR holds other shaders for a compute PSO, to compare
// them with the same resources in a real game. Those are DIR/<digest>-<n>.spv
// with n from 1 to 15, and the slots stay the same. BLACK_TRIAL12 picks n with
// the bits from 256 on. A file DIR/<digest>-stage<s>.spv, with s as in the names
// of BLACK_SHADER_DUMP_DIR, takes the place of that shader in any PSO, for good.
static uint32_t *swapped_module12(const uint8_t digest[32], const char *what, unsigned n, size_t *bytes) {
    const char *dir = getenv("BLACK_SHADER_SWAP_DIR");
    if (!dir || !*dir)
        return NULL;
    char path[512];
    snprintf(path, sizeof(path), "%s/%02x%02x%02x%02x-%s%u.spv", dir, digest[0], digest[1], digest[2], digest[3], what, n);
    FILE *f = fopen(path, "rb");
    if (!f)
        return NULL;
    fseek(f, 0, SEEK_END);
    const long size = ftell(f);
    rewind(f);
    uint32_t *words = size > 20 && !(size % 4) ? malloc((size_t)size) : NULL;
    if (words && fread(words, 1, (size_t)size, f) != (size_t)size) {
        free(words);
        words = NULL;
    }
    fclose(f);
    *bytes = words ? (size_t)size : 0;
    return words;
}

static void swap_pipeline12(Gpu *g, Pipeline12 *p, const Module12 *module, const Slot12 *slots, uint32_t count) {
    static const uint8_t swapped[4] = {0xee, 0xee, 0xee, 0xee}; // No file has this name, so it ends here.
    for (unsigned n = 1; module->stage == 5 && memcmp(p->digest, swapped, 4) && n < SWAPS12; ++n) {
        Module12 other = {.stage = module->stage};
        uint32_t *words = swapped_module12(p->digest, "", n, &other.bytes);
        if (!words)
            continue;
        other.words = words;
        uint8_t digest[32];
        memcpy(digest, p->digest, sizeof(digest));
        memcpy(digest, swapped, sizeof(swapped));
        digest[31] = (uint8_t)n;
        if (!p->swaps)
            p->swaps = calloc(SWAPS12, sizeof(*p->swaps));
        const int rc = !p->swaps ? VK_ERROR_OUT_OF_HOST_MEMORY :
            black_pipeline12(g, &other, 1, slots, count, &p->graphics, NULL, 0, digest, &p->swaps[n]);
        fprintf(stderr, "compat vk12 swap=%02x%02x%02x%02x-%u rc=%d\n", p->digest[0], p->digest[1], p->digest[2],
                p->digest[3], n, rc);
        free(words);
    }
}

// Index only completed pipelines. A compatible clear uses the most recent
// one until the device releases every pipeline together. Dynamic rendering
// never creates a render pass.
static void link_pipeline12(Gpu *g, Pipeline12 *p) {
    p->next = g->pipelines12;
    g->pipelines12 = p;
    const Graphics12 *r = &p->graphics;
    if (p->pass && (!r->count || (r->count == 1 && !r->depth_format))) {
        uint32_t format = r->count ? r->formats[0] : r->depth_format;
        g->clear_passes12[!r->count][__builtin_ctz(r->samples)][format] = p->pass;
    }
}

static int make_pipeline12(Gpu *g, Module12 *modules, uint32_t count, const Slot12 *slots,
                           uint32_t n, const Graphics12 *graphics, const Attribute *attrs, uint32_t na,
                           const uint8_t digest[32], Pipeline12 **out) {
    if (!g || !g->device || !count || count > 5 || n > MAX_SLOTS12 || na > 32)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (graphics->logic && !g->logic12) {
        static atomic_flag warned = ATOMIC_FLAG_INIT;
        if (!atomic_flag_test_and_set(&warned))
            fprintf(stderr, "compat vk12 logicOp unavailable, writing integer source without logic operation\n");
    }
    Graphics12 paired;
    if (graphics->samples == 8 && physical_samples12(g, 8) == 4) {
        paired = *graphics;
        paired.samples = 4;
        // A pair is hidden only when both of its mask bits are clear.
        paired.hidden_samples &= (paired.hidden_samples >> 4) & 15;
        graphics = &paired;
    }
    Pipeline12 **index = &g->pipeline_index12[(digest[0] | digest[1] << 8) % PIPELINE_BUCKETS12];
    for (Pipeline12 *p = *index; p; p = p->same_index) {
        if (p->stage_count && p->attributes == na && !memcmp(p->digest, digest, 32) &&
            !memcmp(&p->graphics, graphics, sizeof(*graphics)) && (!na || !memcmp(p->attrs, attrs, sizeof(*attrs) * na))) {
            *out = p;
            return VK_SUCCESS;
        }
    }
    if (g->pipeline_count12 == MAX_PIPELINES12)
        return VK_ERROR_TOO_MANY_OBJECTS;
    uint8_t caps[5] = {0};
    uint32_t total = 0;
    for (uint32_t i = 0; i < count; total += caps[i++]) {
        const uint32_t *words = modules[i].words;
        for (size_t j = 5; j + 1 < modules[i].bytes / 4 && words[j] == ((2u << 16) | 17u) && caps[i] < 64; j += 2)
            ++caps[i];
    }
    Pipeline12 *p = calloc(1, sizeof(*p) + na * sizeof(*attrs) + total * sizeof(uint16_t));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    p->gpu = g;
    p->graphics = *graphics;
    p->touched = graphics->depth > 1 || graphics->stencil ? DEPTH_TOUCHED12 : 0;
    for (uint32_t i = 0; i < graphics->count && i < 8; ++i)
        p->touched |= !!(graphics->writes[i] & 15) << i;
    p->attributes = (uint8_t)na;
    memcpy(p->digest, digest, 32);
    if (na)
        memcpy(p->attrs, attrs, na * sizeof(*attrs));
    p->stage_count = (uint8_t)count;
    if (count == 1 && modules[0].stage == 5)
        p->grid = modules[0].grid;
    memcpy(p->caps, caps, sizeof(caps));
    for (unsigned i = 0; i < 2 * TARGETS12; ++i)
        atomic_init(&p->shader_library[i / TARGETS12][i % TARGETS12], VK_NULL_HANDLE);
    uint16_t *ids = caps12(p);
    for (uint32_t i = 0; i < count; ++i) {
        p->stages[i] = (uint8_t)modules[i].stage;
        for (uint32_t j = 0; j < caps[i]; ++j)
            *ids++ = (uint16_t)modules[i].words[6 + 2 * j];
    }
    int rc = build_pipeline12(p, modules, count, slots, n);
    if (rc) {
        pipeline_failure12(p, "create", rc);
        release_pipeline12(p);
        return rc;
    }
    dump_modules12(modules, count, digest);
    if (gpu_spans() && graphics->count + graphics->depth_format) {
        char text[256];
        int n = 0;
        for (uint32_t i = 0; i < graphics->count; ++i) {
            uint32_t packed[8];
            unpack_blend12(graphics->writes[i], packed);
            n += snprintf(text + n, sizeof(text) - n, "%s%u:%x", i ? "," : "", graphics->formats[i], packed[7]);
            if (packed[0])
                n += snprintf(text + n, sizeof(text) - n, "b%u.%u.%u", packed[1], packed[2], packed[3]);
        }
        text[n] = 0;
        fprintf(stderr, "compat vk12 targets pso=%02x%02x%02x%02x colors=%s depth=%u.%x stencil=%x\n", digest[0], digest[1],
                digest[2], digest[3], text, graphics->depth_format, graphics->depth, graphics->stencil);
    }
    link_pipeline12(g, p);
    *out = p;
    p->same_index = *index;
    *index = p;
    ++g->pipeline_count12;
    swap_pipeline12(g, p, modules, slots, n);
    return VK_SUCCESS;
}

int black_pipeline12(Gpu *g, Module12 *modules, uint32_t count, const Slot12 *slots,
                     uint32_t n, const Graphics12 *graphics, const Attribute *attrs, uint32_t na,
                     const uint8_t digest[32], Pipeline12 **out) {
    Module12 game[5]; // Whose words, if another shader took their place.
    for (uint32_t i = 0; count <= 5 && i < count; ++i) {
        Module12 *m = &modules[i];
        size_t bytes;
        const uint32_t *other = swapped_module12(digest, "stage", m->stage, &bytes);
        game[i] = (Module12){0};
        if (!other)
            continue;
        black_discard_module12(g, m);
        game[i] = *m;
        m->words = other;
        m->grid = (ClearGrid12){0};
        m->bytes = bytes;
        fprintf(stderr, "compat vk12 swap=%02x%02x%02x%02x stage=%u\n", digest[0], digest[1], digest[2], digest[3],
                m->stage);
    }
    const int rc = make_pipeline12(g, modules, count, slots, n, graphics, attrs, na, digest, out);
    for (uint32_t i = 0; count <= 5 && i < count; ++i)
        if (game[i].words) {
            free((void *)modules[i].words);
            modules[i].words = game[i].words;
            modules[i].bytes = game[i].bytes;
            modules[i].grid = game[i].grid;
        }
    return rc;
}

// Stands in for a game that already created this many pipelines.
void black_test_pipelines12(Gpu *g, uint32_t count) { g->pipeline_count12 = count; }

// Loses the same draws of two pipelines again and again, as a frame loop does.
void black_test_failures12(uint32_t count) {
    Pipeline12 *p[2];
    for (unsigned j = 0; j < 2; ++j) {
        p[j] = calloc(1, sizeof(**p) + 14 * sizeof(Attribute));
        p[j]->attributes = 14;
        p[j]->digest[0] = (uint8_t)(j + 1);
    }
    for (uint32_t i = 0; i < count; ++i)
        for (unsigned j = 0; j < 2; ++j)
            pipeline_failure12(p[j], "descriptors", VK_ERROR_INITIALIZATION_FAILED);
    // With the table full, a reason that has no place in it stays quiet.
    for (uint32_t i = 0; i < 1024; ++i)
        count_failure12(p[0], "slot", i, 1);
    if (new_failure12(p[0], "late"))
        fprintf(stderr, "compat vk12 attribute=late\n");
    free(p[0]);
    free(p[1]);
}

// A clear can precede the first draw. Reuse a compatible pass or retain a
// pass without shaders until its cached framebuffers have been retired.
static int clear_pass12(Gpu *g, uint32_t format, uint32_t samples, int depth, VkRenderPass *out) {
    if (!samples || samples > 64 || (samples & (samples - 1)))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (format >= FORMAT_COUNT12)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    *out = g->clear_passes12[depth][__builtin_ctz(samples)][format];
    if (*out)
        return VK_SUCCESS;
    Pipeline12 *p = calloc(1, sizeof(*p));
    if (!p)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    p->gpu = g;
    p->graphics = (Graphics12){.samples = samples, .count = !depth,
                               .formats = {depth ? 0 : format}, .depth_format = depth ? format : 0};
    int rc = render_pass12(p);
    if (rc) {
        free(p);
        return rc;
    }
    link_pipeline12(g, p);
    *out = p->pass;
    return VK_SUCCESS;
}

static void clear_regions12(Gpu *g, const VkClearAttachment *clear, VkExtent3D size,
                            const int32_t *rects, uint32_t n) {
    for (uint32_t i = 0; i < n; ++i, rects += 4) {
        int32_t x = rects[0] > 0 ? rects[0] : 0, y = rects[1] > 0 ? rects[1] : 0;
        int32_t r = rects[2] < (int32_t)size.width ? rects[2] : (int32_t)size.width;
        int32_t b = rects[3] < (int32_t)size.height ? rects[3] : (int32_t)size.height;
        if (x < r && y < b) {
            VkClearRect rect = {.rect = {{x, y}, {(uint32_t)(r - x), (uint32_t)(b - y)}}, .layerCount = 1};
            vkCmdClearAttachments(g->cmd, 1, clear, 1, &rect);
        }
    }
}

int black_clear_rects12(Gpu *g, Surface12 *s, uint32_t format, uint32_t flags,
                        const float value[4], const int32_t *rects, uint32_t n) {
    if (!g || (flags && !s) || (!s && !g->current->image))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!g->draw)
        g->draw = calloc(1, sizeof(*g->draw));
    if (!g->draw)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (s && s->swizzled && format != 87)
        CHECK(own_image12(g, s));
    uint32_t view = format;
    if (!s || s->swizzled)
        format = display_format12(g, format);
    VkExtent3D size = s ? s->extent : g->extent;
    const int whole = !flags && n == 1 && rects[0] <= 0 && rects[1] <= 0 &&
                      rects[2] >= (int32_t)size.width && rects[3] >= (int32_t)size.height;
    const int partial = !flags && !whole && s && s->layers == 1 && s->samples == VK_SAMPLE_COUNT_1_BIT &&
                        !s->target.whole && !g->tiles.discard && !g->secondary12;
    if (partial && g->rendering && g->draw->spirv12 && g->draw_surface == s && !g->draw_depth12 &&
        g->draw->targets.layout.count == 1 && !g->tiles.dropped && !(g->tiles.idle & 1) &&
        g->draw->area.extent.width == size.width && g->draw->area.extent.height == size.height &&
        g->draw->targets.layout.formats[0] == attachment_format12(g->adapter, format)) {
        VkClearAttachment clear = {.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT};
        memcpy(clear.clearValue.color.float32, value, sizeof(clear.clearValue.color.float32));
        clear_regions12(g, &clear, size, rects, n);
        return VK_SUCCESS;
    }
    VkRenderPass pass = VK_NULL_HANDLE;
    if (!g->tiles.begin)
        CHECK(clear_pass12(g, format, s ? s->samples : 1, !!flags, &pass));
    CHECK(begin(g));
    end_draw(g);
    select_surface(g, flags ? NULL : s, flags ? s : NULL);
    VkImageView color = VK_NULL_HANDLE, depth = VK_NULL_HANDLE;
    VkClearAttachment clear = {0};
    if (flags) {
        g->depth_read12 = 0;
        depth = s->target.view;
        clear.aspectMask = ((flags & 1) ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                           ((flags & 2) ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
        clear.clearValue.depthStencil = (VkClearDepthStencilValue){value[0], (uint32_t)value[1]};
    } else {
        if (s) {
            CHECK(image_view12(g, s, view,
                               s->type == VK_IMAGE_TYPE_1D ? VK_IMAGE_VIEW_TYPE_1D : VK_IMAGE_VIEW_TYPE_2D,
                               rgba, VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT, &color));
        } else {
            CHECK(color_view(g, g->current->image, g->target_format, &g->current->view));
            color = g->current->view;
        }
        clear.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        memcpy(clear.clearValue.color.float32, value, sizeof(clear.clearValue.color.float32));
    }
    TileTargets targets = {
        .layout = {.count = !flags, .samples = s ? s->samples : VK_SAMPLE_COUNT_1_BIT,
                   .formats = {flags ? VK_FORMAT_UNDEFINED : attachment_format12(g->adapter, format)},
                   .depth = flags ? s->format : VK_FORMAT_UNDEFINED,
                   .depth_layout = VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL},
        .colors = {color}, .depth = depth};
    g->tiles.clearing = 1;
    g->tiles.fresh = whole ? &clear.clearValue.color : NULL;
    const int rc = start_tiles12(g, &targets, size, pass);
    g->tiles.fresh = NULL;
    if (!whole && !rc)
        clear_regions12(g, &clear, size, rects, n);
    // A rectangle clear has the same attachment as a draw through that
    // view. Leave the pass for the normal target and area checks at bind.
    if (!rc && partial && !g->tiles.dropped) {
        g->draw->active = NULL;
        g->draw->spirv12 = 1;
    } else if (!rc) {
        end_draw(g);
    }
    g->tiles.clearing = 0;
    return rc;
}
