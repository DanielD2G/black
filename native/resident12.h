#pragma once

// Shader model 6.6 shaders index the D3D12 heaps directly. Every pipeline
// shares one layout for each of the two kinds of heap, and each heap keeps a
// persistent set that only changes with the descriptors. A program binds its
// resource heap next to several sampler heaps, so neither depends on the other.
enum { RESIDENT_CLASSES12 = 9, BLOCK12 = 1024, HEAP_DIRECTORY12 = 4096, HEAP_PAGE12 = 256, IMAGE_CLASS12 = 0,
       BUFFER_CLASS12 = 2, SAMPLER_CLASS12 = 7, COUNTER_CLASS12 = 8, RESIDENT_SETS12 = HELD12 + 1, SKEW_SHIFT12 = 26, SKEW_LIMIT12 = 64, HALF_SKEW12 = 32 };

// Sampled images can sit at their heap index, so that shaders load nothing to
// find them. Each heap then has an array of its own size, which only the last
// binding of a set can have. Heaps above the limit would take too much memory
// and keep the dense array and its map.
enum { IMAGE_BINDING12 = 2 * RESIDENT_CLASSES12, DIRECT_HEAP12 = 131072 };
enum image_modes12 { DIRECT_IMAGES12 = 1, MAPPED_IMAGES12 };

static const struct {
    VkDescriptorType type;
    uint32_t capacity;
} resident_classes12[RESIDENT_CLASSES12] = {
    {VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, 65536},
    {VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER, 16384},
    {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 32768},
    {VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, 16384},
    {VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER, 8192},
    {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 16384},
    {VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER, 16384},
    {VK_DESCRIPTOR_TYPE_SAMPLER, 2048},
    {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 4096}};

// Raw and structured SRVs share this binding. Leave element zero for null.
enum { BUFFER_SLOTS12 = 65536 + 1 };

static int large_buffers12(const Gpu *g) {
    const VkPhysicalDeviceDescriptorIndexingProperties *l = &g->indexed_limits12;
    uint32_t buffers = BUFFER_SLOTS12 + RESIDENT_CLASSES12;
    for (unsigned i = 0; i < RESIDENT_CLASSES12; ++i)
        if (i != BUFFER_CLASS12 && resident_classes12[i].type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER)
            buffers += resident_classes12[i].capacity;
    return l->maxPerStageDescriptorUpdateAfterBindStorageBuffers >= buffers &&
           l->maxDescriptorSetUpdateAfterBindStorageBuffers >= buffers;
}

static uint32_t resident_capacity12(const Gpu *g, uint32_t kind) {
    const VkPhysicalDeviceDescriptorIndexingProperties *l = &g->indexed_limits12;
    if (kind == BUFFER_CLASS12 && large_buffers12(g))
        return BUFFER_SLOTS12;
    // A full sampler heap needs one more element for the null descriptor.
    return resident_classes12[kind].capacity +
           (kind == SAMPLER_CLASS12 && l->maxPerStageDescriptorUpdateAfterBindSamplers > 2048 &&
            l->maxDescriptorSetUpdateAfterBindSamplers > 2048);
}

typedef struct {
    union {
        VkDescriptorImageInfo image;
        VkDescriptorBufferInfo buffer;
    };
    VkBufferView view;
    const void *object; // the Surface12 or Heap12 that the descriptor names
    uint32_t format;
    // How many heap indices select it, and the exclusive or of them, which is
    // the index itself while there is only one.
    uint32_t refs, index;
    uint32_t hash, after; // of its key, and the next element with the same bucket
    uint32_t lost;        // indices that still select it after its object is gone
    uint8_t queued; // one bit for each set that still holds the old value
    uint8_t skew;   // elements between the aligned offset and the view
    uint8_t keyed;  // other indices can find it by its descriptor
    uint8_t cold;   // in the list of those that no index selected
    uint8_t warm;   // an index did again since it got there
} Element12;

typedef struct {
    Element12 *items;
    uint32_t used, allocated, *spare, spares, spare_capacity;
    // Heap index to array element. The shader reads the same map, by index or
    // through pages when there is a directory.
    uint32_t *dense, count, pages;
    uint32_t *directory;
    HostBuffer map;
    // The array element is the heap index. The items stay dense, and an index
    // that loses its descriptor waits for a null one, with one bit for each set.
    int direct;
    uint8_t *emptied;
    // Programs copy the same descriptors to a new place in every frame. All of
    // those share an element, and only the map changes. The key is the
    // descriptor of the program. Elements that no index selects stay for the
    // next frame, and the ones that waited longest make room for others.
    uint32_t (*keys)[16], keys_allocated;
    uint32_t *buckets, *cold, mask, cold_first, cold_count;
    uint16_t *blocks; // indices with an element, for each BLOCK12 of them
} Class12;

typedef struct Resident12 {
    struct Resident12 *next;
    VkDescriptorPool pool;
    unsigned side;   // 0 for resources, 1 for samplers
    // How many of the sets there are. Direct3D 12 forbids a program to replace a
    // descriptor that the GPU can still use, so one set is enough if the device
    // can change the others while the GPU reads it. If not, there is one for the
    // open batch and one for each batch in flight.
    unsigned copies;
    VkDescriptorSet sets[RESIDENT_SETS12];
    uint64_t batches[RESIDENT_SETS12];
    unsigned current, maps[RESIDENT_SETS12]; // classes whose map each set has to rebind
    unsigned filled;           // sets whose direct array holds no undefined element
    uint32_t images;           // elements of the sampled image array
    HostBuffer empty;
    struct {
        uint32_t *list, count, capacity;
    } queue[RESIDENT_SETS12];
    struct {
        VkBufferView view;
        uint64_t batch;
    } *garbage;
    uint32_t garbage_count, garbage_capacity;
    // Objects released since the last call to black_resident_stale12, then the
    // heap indices that name them.
    const void **released;
    uint32_t released_count, released_capacity;
    uint32_t *stale, stale_capacity;
    uint64_t epoch; // of the keys
    Class12 classes[RESIDENT_CLASSES12];
} Resident12;

int black_resident_support12(const Gpu *g) {
    return g && g->resident12;
}

// How shaders find the element of a heap index: 0 through a directory of pages, 1 in a flat map
// that they clamp themselves, 2 in a flat map that the device bounds.
int black_resident_map12(const Gpu *g) {
    return !g->flat_map12 ? 0 : g->bounded12 ? 2 : 1;
}

// Whether the elements of the sampler array are the indices of the sampler heap.
int black_resident_samplers12(const Gpu *g) {
    return g->direct_samplers12;
}

// The elements that a shader can select with the heap index of a sampled image,
// or zero if it needs the map. `largest` is the size of the largest heap so far.
// Shaders that use the map work with either kind of array, but the others do
// not, so the first answer lasts. Without a heap there is no answer yet, and
// shaders use the map.
uint32_t black_resident_images12(Gpu *g, uint32_t largest) {
    if (g->image_elements12 && largest) {
        int none = 0;
        const int mode = largest <= DIRECT_HEAP12 ? DIRECT_IMAGES12 : MAPPED_IMAGES12;
        if (__atomic_compare_exchange_n(&g->image_mode12, &none, mode, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
            fprintf(stderr, "compat vk12 heap images %s, largest heap %u\n",
                    mode == DIRECT_IMAGES12 ? "direct" : "mapped", largest);
    }
    return __atomic_load_n(&g->image_mode12, __ATOMIC_ACQUIRE) == DIRECT_IMAGES12 ? g->image_elements12 : 0;
}

static uint32_t resident_binding12(const Gpu *g, uint32_t kind) {
    return kind == IMAGE_CLASS12 && g->image_elements12 ? IMAGE_BINDING12 : kind;
}

uint32_t black_resident_binding12(const Gpu *g) {
    return resident_binding12(g, IMAGE_CLASS12);
}

// Shaders add the skew only where the device restricts offsets. A view of
// halves starts at any even byte.
int black_resident_skew12(const Gpu *g) {
    const VkPhysicalDeviceLimits *l = &g->adapter->limits;
    return l->minStorageBufferOffsetAlignment > (g->half12 ? 2 : 4) || l->minTexelBufferOffsetAlignment > 1;
}

// The epoch changes when every descriptor has to be written again. The batch
// number also dates copies of upload memory.
int black_resident_state12(Gpu *g, uint64_t out[2]) {
    CHECK(begin(g));
    out[0] = g->object_epoch12;
    out[1] = g->batch;
    return VK_SUCCESS;
}

// A shader masks the index, so the array has to be able to hold the largest
// heap of Direct3D 12. An index without a view needs a null descriptor, or it
// would keep the last one. BLACK_DIRECT_IMAGES12=1 accepts a device without
// null descriptors and a smaller array.
static uint32_t image_elements12(const Gpu *g) {
    const VkPhysicalDeviceDescriptorIndexingProperties *l = &g->indexed_limits12;
    const char *direct = getenv("BLACK_DIRECT_IMAGES12");
    const int forced = direct && *direct == '1';
    if (!g->resident12 || !g->flat_map12 || !g->indexing12.descriptorBindingVariableDescriptorCount ||
        (direct && *direct == '0') || (!g->null12 && !forced))
        return 0;
    uint32_t others = 4096, texels = 0; // with room for the descriptors of the other set
    for (unsigned i = 0; i < RESIDENT_CLASSES12; ++i) {
        others += 1 + (i == IMAGE_CLASS12 ? 0 : resident_capacity12(g, i));
        if (resident_classes12[i].type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER)
            texels += resident_classes12[i].capacity;
    }
    const uint32_t all = 1u << 20;
    uint32_t n = all;
    while (n >= DIRECT_HEAP12 && (n + texels > l->maxPerStageDescriptorUpdateAfterBindSampledImages ||
                                  n + texels > l->maxDescriptorSetUpdateAfterBindSampledImages ||
                                  n + others > l->maxPerStageUpdateAfterBindResources))
        n /= 2;
    return n == all || (n >= DIRECT_HEAP12 && forced) ? n : 0;
}

static void resident_support12(Gpu *g) {
    const VkPhysicalDeviceDescriptorIndexingFeatures *f = &g->indexing12;
    const VkPhysicalDeviceDescriptorIndexingProperties *l = &g->indexed_limits12;
    const char *off = getenv("BLACK_NO_RESIDENT");
    // Zero goes back to two dependent loads for each descriptor that a shader selects.
    const char *flat = getenv("BLACK_FLAT_MAP12");
    g->flat_map12 = !(flat && *flat == '0');
    // Zero keeps a map for samplers too, though their whole heap fits in the array.
    const char *direct = getenv("BLACK_DIRECT_SAMPLERS12");
    g->direct_samplers12 = !(direct && *direct == '0');
    g->resident12 = !(off && *off == '1') && f->descriptorBindingSampledImageUpdateAfterBind &&
        f->runtimeDescriptorArray && f->descriptorBindingPartiallyBound &&
        l->maxPerStageDescriptorUpdateAfterBindSampledImages >= 65536 + 16384 &&
        l->maxPerStageDescriptorUpdateAfterBindStorageImages >= 16384 + 8192 &&
        l->maxPerStageDescriptorUpdateAfterBindStorageBuffers >= 32768 + 16384 + 4096 + RESIDENT_CLASSES12 &&
        l->maxPerStageDescriptorUpdateAfterBindUniformBuffers >= 16384 &&
        l->maxPerStageDescriptorUpdateAfterBindSamplers >= 2048 &&
        l->maxPerStageUpdateAfterBindResources >= 262144;
    g->image_elements12 = image_elements12(g);
    // Zero keeps a set for each batch that can wait.
    const char *one = getenv("BLACK_ONE_HEAP_SET12");
    g->one_heap_set12 = !(one && *one == '0') && f->descriptorBindingUpdateUnusedWhilePending;
    // Zero gives every heap index an element of its own.
    const char *share = getenv("BLACK_SHARE12");
    g->share12 = !(share && *share == '0');
}

static inline unsigned side12(uint32_t kind) { return kind == SAMPLER_CLASS12; }

static uint32_t side_classes12(unsigned side) {
    return side ? 1u << SAMPLER_CLASS12 : ((1u << RESIDENT_CLASSES12) - 1) & ~(1u << SAMPLER_CLASS12);
}

static int resident_layout12(Gpu *g, unsigned side, VkDescriptorSetLayout *out) {
    if (!g->resident_layout12[side]) {
        VkDescriptorSetLayoutBinding bindings[2 * RESIDENT_CLASSES12];
        VkDescriptorBindingFlags flags[2 * RESIDENT_CLASSES12];
        uint32_t n = 0;
        for (uint32_t i = 0; i < 2 * RESIDENT_CLASSES12; ++i) {
            const int map = i >= RESIDENT_CLASSES12;
            const uint32_t kind = i % RESIDENT_CLASSES12;
            if (side12(kind) != side)
                continue;
            bindings[n] = (VkDescriptorSetLayoutBinding){.binding = i,
                .descriptorType = map ? VK_DESCRIPTOR_TYPE_STORAGE_BUFFER : resident_classes12[kind].type,
                .descriptorCount = map ? 1 : resident_capacity12(g, kind),
                .stageFlags = VK_SHADER_STAGE_ALL};
            flags[n] = VK_DESCRIPTOR_BINDING_PARTIALLY_BOUND_BIT | VK_DESCRIPTOR_BINDING_UPDATE_AFTER_BIND_BIT |
                       (g->one_heap_set12 ? VK_DESCRIPTOR_BINDING_UPDATE_UNUSED_WHILE_PENDING_BIT : 0);
            if (i == IMAGE_CLASS12 && g->image_elements12) {
                bindings[n].binding = IMAGE_BINDING12;
                bindings[n].descriptorCount = g->image_elements12;
                flags[n] |= VK_DESCRIPTOR_BINDING_VARIABLE_DESCRIPTOR_COUNT_BIT;
            }
            ++n;
        }
        VkDescriptorSetLayoutBindingFlagsCreateInfo ext = {
            .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_BINDING_FLAGS_CREATE_INFO,
            .bindingCount = n, .pBindingFlags = flags};
        VkDescriptorSetLayoutCreateInfo info = {
            .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO, .pNext = &ext,
            .flags = VK_DESCRIPTOR_SET_LAYOUT_CREATE_UPDATE_AFTER_BIND_POOL_BIT,
            .bindingCount = n, .pBindings = bindings};
        CHECK(vkCreateDescriptorSetLayout(g->device, &info, NULL, &g->resident_layout12[side]));
    }
    *out = g->resident_layout12[side];
    return VK_SUCCESS;
}

static void free_resident12(Gpu *g, Resident12 *r) {
    vkDestroyDescriptorPool(g->device, r->pool, NULL);
    for (uint32_t i = 0; i < r->garbage_count; ++i)
        vkDestroyBufferView(g->device, r->garbage[i].view, NULL);
    for (unsigned i = 0; i < RESIDENT_CLASSES12; ++i) {
        Class12 *c = &r->classes[i];
        for (uint32_t j = 0; j < c->used; ++j)
            vkDestroyBufferView(g->device, c->items[j].view, NULL);
        free_host_buffer(g, &c->map);
        free(c->items);
        free(c->spare);
        free(c->dense);
        free(c->directory);
        free(c->emptied);
        free(c->keys);
        free(c->buckets);
        free(c->cold);
        free(c->blocks);
    }
    free_host_buffer(g, &r->empty);
    for (unsigned i = 0; i < RESIDENT_SETS12; ++i)
        free(r->queue[i].list);
    free(r->garbage);
    free(r->released);
    free(r->stale);
    free(r);
}

// A new object can take the address of a released one, so no descriptor may
// keep naming it. The next bind rewrites only the descriptors that do.
static void release_resident12(Gpu *g, const void *object) {
    for (Resident12 *r = g->residents12; r; r = r->next) {
        if (r->side)
            continue;
        if (r->released_count == r->released_capacity) {
            uint32_t n = r->released_capacity ? r->released_capacity * 2 : 64;
            const void **list = realloc(r->released, n * sizeof(*list));
            if (!list) {
                ++g->object_epoch12;
                return;
            }
            r->released = list;
            r->released_capacity = n;
        }
        r->released[r->released_count++] = object;
    }
}

static int compare_objects12(const void *a, const void *b) {
    const uintptr_t x = (uintptr_t)*(const void *const *)a, y = (uintptr_t)*(const void *const *)b;
    return (x > y) - (x < y);
}

static unsigned object_bit12(const void *object) {
    return (uint64_t)(uintptr_t)object * 0x9e3779b97f4a7c15u >> 58;
}

static int stale_index12(Resident12 *r, uint32_t index, uint32_t *count) {
    if (*count == r->stale_capacity) {
        uint32_t n = r->stale_capacity ? r->stale_capacity * 2 : 64;
        uint32_t *list = realloc(r->stale, n * sizeof(*list));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        r->stale = list;
        r->stale_capacity = n;
    }
    r->stale[(*count)++] = index;
    return VK_SUCCESS;
}

// No other index finds the element from now on.
static void forget_element12(Class12 *c, uint32_t dense) {
    Element12 *e = &c->items[dense];
    if (!e->keyed)
        return;
    uint32_t *at = &c->buckets[e->hash & c->mask];
    while (*at != dense)
        at = &c->items[*at].after;
    *at = e->after;
    e->keyed = 0;
}

// Lists the heap indices whose descriptor names a released object.
int black_resident_stale12(Resident12 *r, const uint32_t **out, uint32_t *count) {
    *out = NULL;
    *count = 0;
    if (!r->released_count)
        return VK_SUCCESS;
    qsort(r->released, r->released_count, sizeof(*r->released), compare_objects12);
    uint64_t some = 0;
    for (uint32_t i = 0; i < r->released_count; ++i)
        some |= 1ull << object_bit12(r->released[i]);
    for (unsigned kind = 0; kind < RESIDENT_CLASSES12; ++kind) {
        Class12 *c = &r->classes[kind];
        if (kind == SAMPLER_CLASS12)
            continue;
        uint32_t lost = 0;
        for (uint32_t i = 1; i < c->used; ++i) {
            Element12 *e = &c->items[i];
            if (!e->object || !(some >> object_bit12(e->object) & 1) ||
                !bsearch(&e->object, r->released, r->released_count, sizeof(*r->released), compare_objects12))
                continue;
            forget_element12(c, i);
            if (e->refs == 1)
                CHECK(stale_index12(r, e->index, count));
            else
                lost += e->lost = e->refs;
            // The new object may even get the old view handle back.
            e->object = NULL;
            if (resident_classes12[kind].type <= VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
                e->image = c->items[0].image;
            else
                e->buffer = c->items[0].buffer;
        }
        for (uint32_t block = 0; lost; ++block) {
            for (uint32_t i = block * BLOCK12; c->blocks[block] && i < c->count && i < (block + 1) * BLOCK12; ++i) {
                Element12 *e = &c->items[c->dense[i]];
                if (!e->lost)
                    continue;
                --e->lost;
                --lost;
                CHECK(stale_index12(r, i, count));
            }
        }
    }
    r->released_count = 0;
    *out = r->stale;
    return VK_SUCCESS;
}

static void free_residents12(Gpu *g) {
    while (g->residents12) {
        Resident12 *r = g->residents12;
        g->residents12 = r->next;
        free_resident12(g, r);
    }
    for (unsigned i = 0; i < 2; ++i) {
        vkDestroyDescriptorSetLayout(g->device, g->resident_layout12[i], NULL);
        g->resident_layout12[i] = VK_NULL_HANDLE;
        free(g->resident_images12[i].list);
        memset(&g->resident_images12[i], 0, sizeof(g->resident_images12[i]));
    }
    free(g->moved_images12);
    g->moved_images12 = NULL;
    g->moved_count12 = g->moved_capacity12 = 0;
}

static int append_resident12(Resident12 *r, unsigned which, uint32_t item) {
    if (r->queue[which].count == r->queue[which].capacity) {
        uint32_t n = r->queue[which].capacity ? r->queue[which].capacity * 2 : 256;
        uint32_t *list = realloc(r->queue[which].list, n * sizeof(*list));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        r->queue[which].list = list;
        r->queue[which].capacity = n;
    }
    r->queue[which].list[r->queue[which].count++] = item;
    return VK_SUCCESS;
}

// `queued` belongs to what the item names.
static int queue_item12(Resident12 *r, uint8_t *queued, uint32_t item) {
    for (unsigned i = 0; i < r->copies; ++i) {
        if (*queued & (1u << i))
            continue;
        CHECK(append_resident12(r, i, item));
        *queued |= 1u << i;
    }
    return VK_SUCCESS;
}

static int queue_resident12(Resident12 *r, uint32_t kind, uint32_t dense) {
    return queue_item12(r, &r->classes[kind].items[dense].queued, kind << 24 | dense);
}

// A direct array needs a null descriptor where a map would name element zero.
// The number after the last class marks these entries.
static int empty_image12(Resident12 *r, uint32_t index) {
    return queue_item12(r, &r->classes[IMAGE_CLASS12].emptied[index], (uint32_t)RESIDENT_CLASSES12 << 24 | index);
}

static void write_maps12(Gpu *g, Resident12 *r, unsigned which) {
    for (unsigned kind; r->maps[which]; r->maps[which] &= r->maps[which] - 1) {
        kind = __builtin_ctz(r->maps[which]);
        const Class12 *c = &r->classes[kind];
        VkDescriptorBufferInfo info = {c->dense ? c->map.buffer : r->empty.buffer, 0, VK_WHOLE_SIZE};
        VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            .dstSet = r->sets[which], .dstBinding = RESIDENT_CLASSES12 + kind, .descriptorCount = 1,
            .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, .pBufferInfo = &info};
        vkUpdateDescriptorSets(g->device, 1, &write, 0, NULL);
    }
}

static int resident_element12(Class12 *c, uint32_t capacity, uint32_t *out) {
    if (c->spares) {
        *out = c->spare[--c->spares];
        return VK_SUCCESS;
    }
    if (c->used == capacity)
        return VK_ERROR_TOO_MANY_OBJECTS;
    if (c->used == c->allocated) {
        uint32_t n = c->allocated ? c->allocated * 2 : 64;
        Element12 *items = realloc(c->items, n * sizeof(*items));
        if (!items)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        memset(items + c->allocated, 0, (n - c->allocated) * sizeof(*items));
        c->items = items;
        c->allocated = n;
    }
    *out = c->used++;
    return VK_SUCCESS;
}

static int null_sampler12(Gpu *g, VkSampler *out) {
    uint32_t id, d[13] = {0, 3, 3, 3, 0, 1, 1};
    const float max = VK_LOD_CLAMP_NONE;
    memcpy(&d[12], &max, sizeof(max));
    CHECK(sampler12(g, d, &id));
    *out = g->material->objects[id].sampler;
    return VK_SUCCESS;
}

// Every element of the array holds a sampler, so any index that a shader masks is valid.
static int direct_samplers12(Gpu *g, Resident12 *r) {
    Class12 *c = &r->classes[SAMPLER_CLASS12];
    VkSampler null;
    CHECK(null_sampler12(g, &null));
    for (uint32_t i = 0, element; i < resident_classes12[SAMPLER_CLASS12].capacity; ++i) {
        CHECK(resident_element12(c, resident_classes12[SAMPLER_CLASS12].capacity, &element));
        c->items[element].image.sampler = null;
        CHECK(queue_resident12(r, SAMPLER_CLASS12, element));
    }
    return VK_SUCCESS;
}

static int write_sampler12(Gpu *g, Resident12 *r, uint32_t index, const Bound12 *item, uint32_t *element) {
    Class12 *c = &r->classes[SAMPLER_CLASS12];
    if (index >= c->used)
        return VK_ERROR_INITIALIZATION_FAILED;
    VkSampler next;
    if (item) {
        uint32_t id;
        if (!g->ahead12)
            CHECK(begin(g));
        CHECK(sampler12(g, item->sampler, &id));
        next = g->material->objects[id].sampler;
        *element = index;
    } else {
        CHECK(null_sampler12(g, &next));
    }
    if (c->items[index].image.sampler == next)
        return VK_SUCCESS;
    c->items[index].image.sampler = next;
    return queue_resident12(r, SAMPLER_CLASS12, index);
}

// Element zero stands for every descriptor that the heap does not hold.
static int null_element12(Gpu *g, Resident12 *r, uint32_t kind) {
    if (kind == SAMPLER_CLASS12 && g->direct_samplers12)
        return direct_samplers12(g, r);
    uint32_t dense;
    CHECK(resident_element12(&r->classes[kind], resident_capacity12(g, kind), &dense));
    Element12 *e = &r->classes[kind].items[dense];
    switch (resident_classes12[kind].type) {
    case VK_DESCRIPTOR_TYPE_SAMPLER:
        CHECK(null_sampler12(g, &e->image.sampler));
        break;
    case VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE:
        e->image.imageLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
        break;
    case VK_DESCRIPTOR_TYPE_STORAGE_IMAGE:
        e->image.imageLayout = VK_IMAGE_LAYOUT_GENERAL;
        break;
    default:
        e->buffer.range = VK_WHOLE_SIZE;
    }
    return g->null12 || kind == SAMPLER_CLASS12 ? queue_resident12(r, kind, dense) : VK_SUCCESS;
}

static uint32_t resident_copies12(const Gpu *g) {
    return g->one_heap_set12 ? 1 : g->held_limit12 + 1;
}

static void resident_counts12(const Gpu *g, uint32_t classes, uint32_t images, uint32_t counts[8]) {
    counts[VK_DESCRIPTOR_TYPE_STORAGE_BUFFER] = __builtin_popcount(classes);
    for (unsigned i = 0; i < RESIDENT_CLASSES12; ++i)
        if (classes & 1u << i)
            counts[resident_classes12[i].type] += i == IMAGE_CLASS12 ? images : resident_capacity12(g, i);
}

// A pair of full heaps can be bound together. Include each class's map and
// each copy that can still belong to a pending batch.
static uint32_t resident_pool_need12(const Gpu *g) {
    uint32_t counts[8] = {0}, total = 0;
    uint32_t images = g->image_elements12 ? g->image_elements12 : resident_capacity12(g, IMAGE_CLASS12);
    resident_counts12(g, side_classes12(0) | side_classes12(1), images > 1000000 ? 1000000 : images, counts);
    for (unsigned i = 0; i < 8; ++i)
        total += counts[i];
    return resident_copies12(g) * total;
}

static int build_resident12(Gpu *g, Resident12 *r) {
    VkDescriptorSetLayout layouts[RESIDENT_SETS12];
    uint32_t images[RESIDENT_SETS12];
    CHECK(material(g));
    CHECK(resident_layout12(g, r->side, &layouts[0]));
    const uint32_t classes = side_classes12(r->side);
    r->copies = resident_copies12(g);
    for (unsigned i = 0; i < r->copies; ++i) {
        layouts[i] = layouts[0];
        images[i] = r->images;
        r->maps[i] = classes;
    }
    uint32_t counts[8] = {0}, n = 0;
    VkDescriptorPoolSize sizes[8];
    resident_counts12(g, classes, r->images, counts);
    for (uint32_t i = 0; i < 8; ++i)
        if (counts[i])
            sizes[n++] = (VkDescriptorPoolSize){i, r->copies * counts[i]};
    VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
        .flags = VK_DESCRIPTOR_POOL_CREATE_UPDATE_AFTER_BIND_BIT,
        .maxSets = r->copies, .poolSizeCount = n, .pPoolSizes = sizes};
    const int64_t held = ledger_pooled();
    CHECK(vkCreateDescriptorPool(g->device, &pool, NULL, &r->pool));
    VkDescriptorSetVariableDescriptorCountAllocateInfo variable = {
        .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_VARIABLE_DESCRIPTOR_COUNT_ALLOCATE_INFO,
        .descriptorSetCount = r->copies, .pDescriptorCounts = images};
    VkDescriptorSetAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .pNext = g->image_elements12 && !r->side ? &variable : NULL,
        .descriptorPool = r->pool, .descriptorSetCount = r->copies, .pSetLayouts = layouts};
    CHECK(vkAllocateDescriptorSets(g->device, &alloc, r->sets));
    ledger_pool(LEDGER_HEAP, held);
    size_t bytes = (HEAP_DIRECTORY12 + HEAP_PAGE12) * sizeof(uint32_t);
    CHECK(host_buffer(g, &r->empty, bytes, VK_BUFFER_USAGE_STORAGE_BUFFER_BIT));
    memset(r->empty.mapped, 0, bytes);
    for (uint32_t i = 0; i < RESIDENT_CLASSES12; ++i)
        if (classes & 1u << i)
            CHECK(null_element12(g, r, i));
    return VK_SUCCESS;
}

int black_resident_open12(Gpu *g, unsigned side, uint32_t count, Resident12 **out) {
    if (!g || !g->resident12 || side > 1 || count > 1000000)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    Resident12 *r = calloc(1, sizeof(*r));
    if (!r)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    r->side = side;
    for (unsigned i = 0; i < RESIDENT_CLASSES12; ++i)
        r->classes[i].count = side12(i) == side ? count : 0;
    const int direct = r->classes[IMAGE_CLASS12].direct = !side && black_resident_images12(g, 0) != 0;
    const uint32_t capacity = resident_classes12[IMAGE_CLASS12].capacity;
    r->images = direct ? count : g->image_elements12 && count < capacity ? count + 1 : capacity;
    int rc = direct && count > g->image_elements12 ? VK_ERROR_FEATURE_NOT_PRESENT : build_resident12(g, r);
    if (rc) {
        free_resident12(g, r);
        return rc;
    }
    r->next = g->residents12;
    g->residents12 = r;
    *out = r;
    return VK_SUCCESS;
}

// Returns VK_NOT_READY while a batch can still read the sets.
int black_resident_close12(Gpu *g, Resident12 *r) {
    for (unsigned i = 0; i < r->copies; ++i)
        if (in_flight(g, r->batches[i]))
            return VK_NOT_READY;
    Resident12 **at = &g->residents12;
    while (*at && *at != r)
        at = &(*at)->next;
    if (*at)
        *at = r->next;
    free_resident12(g, r);
    return VK_SUCCESS;
}

static uint32_t class_capacity12(const Gpu *g, const Resident12 *r, uint32_t kind) {
    return r->classes[kind].direct ? r->classes[kind].count + 1
         : kind == IMAGE_CLASS12 ? r->images : resident_capacity12(g, kind);
}

static int resident_map12(Gpu *g, Resident12 *r, uint32_t kind) {
    Class12 *c = &r->classes[kind];
    if (c->dense)
        return VK_SUCCESS;
    // The word after a flat map stands for every index past the heap.
    size_t words = g->flat_map12 ? (size_t)c->count + 1
        : HEAP_DIRECTORY12 + HEAP_PAGE12 + ((size_t)c->count + HEAP_PAGE12 - 1) / HEAP_PAGE12 * HEAP_PAGE12;
    if (!g->flat_map12 && !c->directory && !(c->directory = calloc(HEAP_DIRECTORY12, sizeof(uint32_t))))
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (!c->map.buffer)
        CHECK(host_buffer(g, &c->map, words * sizeof(uint32_t), VK_BUFFER_USAGE_STORAGE_BUFFER_BIT));
    uint32_t *map = c->map.mapped;
    memset(map, 0, words * sizeof(uint32_t));
    // The page after the directory maps every index to element zero.
    for (unsigned i = 0; c->directory && i < HEAP_DIRECTORY12; ++i)
        map[i] = HEAP_DIRECTORY12;
    // Shaders older than the first heap go through the map all the same.
    for (uint32_t i = 0; c->direct && i < c->count; ++i)
        map[i] = i;
    if (c->direct && !c->emptied && !(c->emptied = calloc(c->count, 1)))
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (!c->blocks && !(c->blocks = calloc(c->count / BLOCK12 + 1, sizeof(*c->blocks))))
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (g->share12 && !c->direct && kind != SAMPLER_CLASS12) {
        const uint32_t n = 1u << (32 - __builtin_clz(class_capacity12(g, r, kind) - 1));
        c->mask = n - 1;
        if ((!c->cold && !(c->cold = calloc(n, sizeof(uint32_t)))) ||
            (!c->buckets && !(c->buckets = calloc(n, sizeof(uint32_t)))))
            return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    c->pages = 1;
    c->dense = calloc(c->count, sizeof(uint32_t));
    if (!c->dense)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    for (unsigned i = 0; i < r->copies; ++i)
        r->maps[i] |= 1u << kind;
    return VK_SUCCESS;
}

static void map_element12(Class12 *c, uint32_t index, uint32_t dense) {
    volatile uint32_t *map = c->map.mapped;
    uint32_t page = index / HEAP_PAGE12;
    c->dense[index] = dense;
    if (c->direct)
        return;
    dense |= (uint32_t)c->items[dense].skew << SKEW_SHIFT12;
    if (!c->directory) {
        map[index] = dense;
        return;
    }
    if (!c->directory[page]) {
        if (!dense)
            return;
        c->directory[page] = HEAP_DIRECTORY12 + HEAP_PAGE12 * c->pages++;
        map[c->directory[page] + index % HEAP_PAGE12] = dense;
        map[page] = c->directory[page];
        return;
    }
    map[c->directory[page] + index % HEAP_PAGE12] = dense;
}

static int discard_view12(Gpu *g, Resident12 *r, VkBufferView view) {
    if (!view)
        return VK_SUCCESS;
    if (r->garbage_count == r->garbage_capacity) {
        uint32_t n = r->garbage_capacity ? r->garbage_capacity * 2 : 64;
        void *list = realloc(r->garbage, n * sizeof(*r->garbage));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        r->garbage = list;
        r->garbage_capacity = n;
    }
    r->garbage[r->garbage_count].view = view;
    r->garbage[r->garbage_count++].batch = g->batch;
    return VK_SUCCESS;
}

static uint32_t hash_descriptor12(const uint32_t key[16]) {
    uint64_t w[8];
    memcpy(w, key, sizeof(w));
    const uint64_t h = fold12(w[0] ^ 0xa0761d6478bd642fu, w[1] ^ 0xe7037ed1a0b428dbu) ^
                       fold12(w[2] ^ 0x8ebc6af09c88c6e3u, w[3] ^ 0x589965cc75374cc3u) ^
                       fold12(w[4] ^ 0x1d8e4e27c47d124fu, w[5] ^ 0xeb44accab455d165u) ^
                       fold12(w[6] ^ 0x9c6e6877736c46e3u, w[7] ^ 0x2f0b4c47d5a4d1b9u);
    return (uint32_t)(h ^ h >> 32);
}

// Whether indices of this class can share elements now.
static int shares12(const Gpu *g, Resident12 *r, const Class12 *c) {
    if (!c->buckets || trial_off12(TRIAL_SHARE12))
        return 0;
    if (r->epoch != g->object_epoch12) {
        for (unsigned i = 0; i < RESIDENT_CLASSES12; ++i) {
            Class12 *all = &r->classes[i];
            if (all->buckets)
                memset(all->buckets, 0, (all->mask + 1) * sizeof(uint32_t));
            for (uint32_t j = 0; j < all->used; ++j)
                all->items[j].keyed = 0;
        }
        r->epoch = g->object_epoch12;
    }
    return 1;
}

// Clears an element that nothing selects any more. A queued write would name an
// object that may be gone.
static int clear_element12(Gpu *g, Resident12 *r, uint32_t kind, uint32_t dense) {
    Class12 *c = &r->classes[kind];
    Element12 *e = &c->items[dense], *null = &c->items[0];
    forget_element12(c, dense);
    CHECK(discard_view12(g, r, e->view));
    *e = (Element12){.image = null->image, .queued = e->queued, .cold = e->cold};
    if (kind != SAMPLER_CLASS12 && resident_classes12[kind].type > VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
        e->buffer = null->buffer;
    return VK_SUCCESS;
}

static void cool_element12(Class12 *c, uint32_t dense) {
    c->items[dense].cold = 1;
    c->cold[(c->cold_first + c->cold_count++) & c->mask] = dense;
}

static int take_element12(Gpu *g, Resident12 *r, uint32_t kind, uint32_t *out) {
    Class12 *c = &r->classes[kind];
    const uint32_t capacity = class_capacity12(g, r, kind);
    while (!c->spares && c->cold_count && (c->used == capacity || c->cold_count > capacity / 2)) {
        const uint32_t dense = c->cold[c->cold_first++ & c->mask];
        Element12 *e = &c->items[dense];
        --c->cold_count;
        const int warm = e->warm;
        e->cold = e->warm = 0;
        if (e->refs)
            continue;
        if (warm) {
            cool_element12(c, dense);
            continue;
        }
        CHECK(clear_element12(g, r, kind, dense));
        *out = dense;
        return VK_SUCCESS;
    }
    return resident_element12(c, capacity, out);
}

static void select_element12(Class12 *c, uint32_t index, uint32_t dense) {
    Element12 *e = &c->items[dense];
    ++e->refs;
    e->index ^= index;
    e->warm = e->cold;
    ++c->blocks[index / BLOCK12];
    map_element12(c, index, dense);
}

// The index leaves its element. The map still names it.
static int leave_element12(Gpu *g, Resident12 *r, uint32_t kind, uint32_t index) {
    Class12 *c = &r->classes[kind];
    const uint32_t dense = c->dense[index];
    Element12 *e = &c->items[dense];
    if (e->refs == 1 && !e->keyed && !e->cold && c->spares == c->spare_capacity) {
        uint32_t n = c->spare_capacity ? c->spare_capacity * 2 : 64;
        uint32_t *list = realloc(c->spare, n * sizeof(*list));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        c->spare = list;
        c->spare_capacity = n;
    }
    c->dense[index] = 0;
    --c->blocks[index / BLOCK12];
    e->index ^= index;
    if (--e->refs)
        return VK_SUCCESS;
    if (e->keyed) {
        if (!e->cold)
            cool_element12(c, dense);
        return VK_SUCCESS;
    }
    if (!e->cold)
        c->spare[c->spares++] = dense;
    return clear_element12(g, r, kind, dense);
}

static int name_element12(Class12 *c, uint32_t dense, const uint32_t key[16]) {
    if (dense >= c->keys_allocated) {
        void *keys = realloc(c->keys, c->allocated * sizeof(*c->keys));
        if (!keys)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        c->keys = keys;
        c->keys_allocated = c->allocated;
    }
    Element12 *e = &c->items[dense];
    memcpy(c->keys[dense], key, sizeof(*c->keys));
    e->hash = hash_descriptor12(key);
    e->after = c->buckets[e->hash & c->mask];
    c->buckets[e->hash & c->mask] = dense;
    e->keyed = 1;
    return VK_SUCCESS;
}

// Selects the element that already holds a descriptor, if there is one. Whatever
// made it wrong would have made it wrong for the other indices too.
int black_resident_reuse12(Gpu *g, Resident12 *r, uint32_t kind, uint32_t index, const uint32_t key[16]) {
    if (kind >= RESIDENT_CLASSES12 || index >= r->classes[kind].count)
        return 0;
    Class12 *c = &r->classes[kind];
    if (!shares12(g, r, c))
        return 0;
    const uint32_t hash = hash_descriptor12(key);
    uint32_t dense = c->buckets[hash & c->mask];
    while (dense && (c->items[dense].hash != hash || memcmp(c->keys[dense], key, sizeof(*c->keys))))
        dense = c->items[dense].after;
    if (!dense)
        return 0;
    if (c->dense[index] == dense)
        return 1;
    if (c->dense[index] && leave_element12(g, r, kind, index))
        return 0;
    select_element12(c, index, dense);
    return 1;
}

static int track_image12(Gpu *g, Surface12 *s, int plane) {
    if (!s)
        return VK_SUCCESS;
    s->resident_planes |= plane;
    if (s->resident)
        return VK_SUCCESS;
    unsigned tier = resident_tier12(s);
    if (g->resident_images12[tier].count == g->resident_images12[tier].capacity) {
        uint32_t n = g->resident_images12[tier].capacity ? g->resident_images12[tier].capacity * 2 : 256;
        Surface12 **list = realloc(g->resident_images12[tier].list, n * sizeof(*list));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        g->resident_images12[tier].list = list;
        g->resident_images12[tier].capacity = n;
    }
    // Then noting a change cannot fail.
    const uint32_t all = g->resident_images12[0].capacity + g->resident_images12[1].capacity;
    if (g->moved_capacity12 < all) {
        Surface12 **list = realloc(g->moved_images12, all * sizeof(*list));
        if (!list)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        g->moved_images12 = list;
        g->moved_capacity12 = all;
    }
    g->resident_images12[tier].list[g->resident_images12[tier].count++] = s;
    s->resident = g->resident_images12[tier].count;
    s->target.named = s;
    move_image12(g, s);
    return VK_SUCCESS;
}

static int resident_image12(Gpu *g, const Bound12 *item, int storage, VkDescriptorImageInfo *info) {
    Surface12 *s = item->surface;
    const uint32_t *d = item->sampler;
    if (!s || (storage && d[1] == 8 && !g->sliced3d && d[5] != mip_size(s->extent.depth, d[2])) ||
        (storage && (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    // The heap keeps the view, so the surface cannot change images any more.
    if (s == g->exchange.surface) {
        s->pinned = 1;
        CHECK(retire_exchange12(g));
    }
    CHECK(shader_image_view12(g, s, d, d[8], d[9], &info->imageView));
    info->imageLayout = shader_layout12(s);
    const int plane = !storage && depth_image12(s) ? sampled_plane12(d) : 0;
    if (s->slices) {
        for (uint32_t l = 0; l < s->slices->count; ++l)
            CHECK(track_image12(g, s->slices->list[l], plane));
        return VK_SUCCESS;
    }
    return track_image12(g, s, plane);
}

static int resident_buffer12(Gpu *g, uint32_t kind, uint32_t dense, const Bound12 *item,
                             VkDescriptorBufferInfo *info) {
    const Slot12 slot = {.type = resident_classes12[kind].type, .binding = dense,
                         .kind = kind == 6 ? 2 : kind >= 3 ? 1 : 0};
    if (item->sampler[3]) {
        // The recorded barriers order accesses through the heap.
        Heap12 *h = item->heap;
        if (h->initialize)
            access12(g, h, VK_ACCESS_TRANSFER_WRITE_BIT);
        h->resident = 1;
        const VkAccessFlags access = h->access;
        const uint64_t batch = h->batch;
        const uint64_t order = h->order;
        const int writes = g->tracked_writes12, unseen = g->resident_writes12;
        h->access = 0;
        int rc = buffer_descriptor12(g, &slot, item, info);
        g->tracked_writes12 = writes;
        g->resident_writes12 = unseen;
        h->order = order;
        h->access = access;
        h->batch = batch;
        return rc ? refused_buffer12(g, NULL, &slot, dense, item, rc) : rc;
    }
    int rc = buffer_descriptor12(g, &slot, item, info);
    return rc ? refused_buffer12(g, NULL, &slot, dense, item, rc) : rc;
}

static int resident_view12(Gpu *g, uint32_t dxgi, VkDescriptorType type,
                           const VkDescriptorBufferInfo *buffer, VkBufferView *out) {
    DescriptorBatch12 one = {0};
    int rc = texel_descriptor12(g, &one, dxgi, type, buffer, out);
    free(one.texels);
    return rc;
}

// D3D12 starts a view at any element. Begin at the aligned element before it.
// A structure of halves can also start in the middle of a word. HALF_SKEW12
// says so to the shader, and is free up to an alignment of 128 bytes.
static uint32_t skew_buffer12(const Gpu *g, VkDescriptorType type, Bound12 *item) {
    const VkPhysicalDeviceLimits *l = &g->adapter->limits;
    const int texel = type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER || type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;
    if (!item->sampler[3] || !(texel || type == VK_DESCRIPTOR_TYPE_STORAGE_BUFFER))
        return 0;
    const uint64_t align = texel ? l->minTexelBufferOffsetAlignment : l->minStorageBufferOffsetAlignment;
    const uint64_t offset = item->sampler[0] | ((uint64_t)item->sampler[1] << 32);
    const uint32_t size = !texel ? 4 : dxgi_format12(item->sampler[2]) ? surface_formats12[item->sampler[2]].bytes : 0;
    const uint32_t half = !texel && offset % 4 == 2 && align <= 4 * HALF_SKEW12 ? 2 : 0;
    for (uint32_t k = 0; size && k < SKEW_LIMIT12 && (uint64_t)k * size + half <= offset; ++k) {
        const uint32_t before = k * size + half;
        const uint64_t start = offset - before;
        if (start % align)
            continue;
        if (item->bytes > UINT32_MAX - before)
            return 0;
        item->sampler[0] = (uint32_t)start;
        item->sampler[1] = (uint32_t)(start >> 32);
        item->bytes += before;
        return half ? k | HALF_SKEW12 : k;
    }
    return 0;
}

// Whether a descriptor needs nothing that only an open batch can do.
static int early_item12(const Gpu *g, uint32_t kind, const Bound12 *item) {
    if (kind == SAMPLER_CLASS12)
        return 1;
    if (resident_classes12[kind].type <= VK_DESCRIPTOR_TYPE_STORAGE_IMAGE) {
        const Surface12 *s = item->surface;
        return s && s != g->exchange.surface && !s->slices;
    }
    return item->sampler[3] && item->heap && !item->heap->initialize;
}

// A null item empties the heap entry. With a key, other indices can share the
// element until its object goes.
int black_resident_write12(Gpu *g, Resident12 *r, uint32_t kind, uint32_t index, const Bound12 *item,
                           const uint32_t *key, uint32_t *element) {
    if (kind >= RESIDENT_CLASSES12 || index >= r->classes[kind].count)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->ahead12 && item && !early_item12(g, kind, item))
        return VK_NOT_READY;
    if (kind == SAMPLER_CLASS12 && g->direct_samplers12)
        return write_sampler12(g, r, index, item, element);
    Class12 *c = &r->classes[kind];
    uint32_t dense = c->dense ? c->dense[index] : 0;
    if (!item) {
        if (dense) {
            CHECK(leave_element12(g, r, kind, index));
            map_element12(c, index, 0);
            if (c->direct)
                return empty_image12(r, index);
        }
        return VK_SUCCESS;
    }
    const VkDescriptorType type = resident_classes12[kind].type;
    Element12 next = {0};
    if (!g->ahead12)
        CHECK(begin(g));
    if (type == VK_DESCRIPTOR_TYPE_SAMPLER) {
        uint32_t id;
        CHECK(sampler12(g, item->sampler, &id));
        next.image.sampler = g->material->objects[id].sampler;
    } else if (type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE || type == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE) {
        CHECK(resident_image12(g, item, type == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, &next.image));
        next.object = item->surface;
    } else {
        Bound12 start = *item;
        // Counters are aligned already, and their shaders expect no skew.
        if (kind != COUNTER_CLASS12)
            next.skew = skew_buffer12(g, type, &start);
        CHECK(resident_buffer12(g, kind, index, &start, &next.buffer));
        next.format = item->sampler[2];
        if (item->sampler[3])
            next.object = item->heap;
    }
    CHECK(resident_map12(g, r, kind));
    if (!shares12(g, r, c))
        key = NULL;
    const int texel = type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER || type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;
    const int image = type == VK_DESCRIPTOR_TYPE_SAMPLER || type <= VK_DESCRIPTOR_TYPE_STORAGE_IMAGE;
    Element12 *e = &c->items[dense];
    // An element that belongs to this index alone changes in place.
    if (dense && !key && !e->keyed && e->refs == 1) {
        if (e->format == next.format &&
            (image ? e->image.imageView == next.image.imageView && e->image.sampler == next.image.sampler &&
                         e->image.imageLayout == next.image.imageLayout
                   : e->buffer.buffer == next.buffer.buffer && e->buffer.offset == next.buffer.offset &&
                         e->buffer.range == next.buffer.range)) {
            e->object = next.object;
            if (e->skew != next.skew) {
                e->skew = next.skew;
                map_element12(c, index, dense);
            }
            *element = dense;
            return VK_SUCCESS;
        }
        if (texel)
            CHECK(resident_view12(g, next.format, type, &next.buffer, &next.view));
        CHECK(discard_view12(g, r, e->view));
        next.refs = 1;
        next.index = index;
        next.cold = e->cold;
        next.queued = e->queued;
        *e = next;
        map_element12(c, index, dense);
    } else {
        if (texel)
            CHECK(resident_view12(g, next.format, type, &next.buffer, &next.view));
        int rc = dense ? leave_element12(g, r, kind, index) : VK_SUCCESS;
        if (!rc)
            rc = take_element12(g, r, kind, &dense);
        if (rc) {
            vkDestroyBufferView(g->device, next.view, NULL);
            if (c->dense[index] != dense)
                map_element12(c, index, 0);
            return rc;
        }
        e = &c->items[dense];
        next.queued = e->queued;
        *e = next;
        select_element12(c, index, dense);
        if (key)
            CHECK(name_element12(c, dense, key));
    }
    *element = dense;
    return queue_resident12(r, kind, dense);
}

// Nothing is undefined in a direct array, whatever index a shader reads.
static void fill_images12(Gpu *g, Resident12 *r, unsigned which) {
    enum { CHUNK = 1024 };
    VkDescriptorImageInfo null[CHUNK];
    for (uint32_t i = 0; i < CHUNK; ++i)
        null[i] = r->classes[IMAGE_CLASS12].items[0].image;
    for (uint32_t at = 0; at < r->images; at += CHUNK) {
        VkWriteDescriptorSet write = {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            .dstSet = r->sets[which], .dstBinding = IMAGE_BINDING12, .dstArrayElement = at,
            .descriptorCount = r->images - at < CHUNK ? r->images - at : CHUNK,
            .descriptorType = VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE, .pImageInfo = null};
        vkUpdateDescriptorSets(g->device, 1, &write, 0, NULL);
    }
}

static void flush_resident12(Gpu *g, Resident12 *r, unsigned which) {
    enum { CHUNK = 64, BUFFERS = 2 * CHUNK };
    VkWriteDescriptorSet writes[CHUNK];
    VkDescriptorImageInfo images[CHUNK]; // those of the direct array, which come in runs
    VkDescriptorBufferInfo buffers[BUFFERS];
    uint32_t n = 0, held = 0, used = 0;
    const uint32_t *list = r->queue[which].list;
    const uint32_t count = r->queue[which].count;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t item = list[i], kind = item >> 24, dense = item & 0xffffff;
        Element12 *e;
        if (kind == RESIDENT_CLASSES12) {
            kind = IMAGE_CLASS12;
            Class12 *c = &r->classes[kind];
            c->emptied[dense] &= ~(1u << which);
            if (c->dense[dense])
                continue; // it got another descriptor, which has its own entry
            e = &c->items[0];
        } else {
            const Class12 *c = &r->classes[kind];
            e = &c->items[dense];
            e->queued &= ~(1u << which);
            if (c->direct) {
                if (!dense || c->dense[e->index] != dense)
                    continue; // the index lost it, and has its own entry too
                dense = e->index;
            }
        }
        const VkDescriptorType type = resident_classes12[kind].type;
        if (!g->null12 && kind != SAMPLER_CLASS12 &&
            (type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE || type == VK_DESCRIPTOR_TYPE_STORAGE_IMAGE
                 ? !e->image.imageView : !e->buffer.buffer))
            continue;
        // Programs copy whole tables, so an image often follows the one before it.
        const int direct = kind == IMAGE_CLASS12 && r->classes[kind].direct;
        if (direct) {
            images[held++] = e->image;
            VkWriteDescriptorSet *last = n ? &writes[n - 1] : NULL;
            if (last && last->dstBinding == IMAGE_BINDING12 && last->dstArrayElement + last->descriptorCount == dense) {
                if (++last->descriptorCount && held < CHUNK)
                    continue;
                vkUpdateDescriptorSets(g->device, n, writes, 0, NULL);
                n = held = used = 0;
                continue;
            }
        }
        VkWriteDescriptorSet *w = &writes[n++];
        *w = (VkWriteDescriptorSet){.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            .dstSet = r->sets[which], .dstBinding = resident_binding12(g, kind), .dstArrayElement = dense,
            .descriptorCount = 1, .descriptorType = type};
        if (type <= VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
            w->pImageInfo = direct ? &images[held - 1] : &e->image;
        else if (type == VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER || type == VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER)
            w->pTexelBufferView = &e->view;
        else if (i + 1 < count && list[i + 1] == item + 1) {
            // Consecutive slots in a table can share one Vulkan write. Stop
            // at the first gap or skipped null, preserving the queue order.
            const uint32_t start = used;
            w->pBufferInfo = &buffers[start];
            buffers[used++] = e->buffer;
            while (used < BUFFERS && i + 1 < count && list[i + 1] == item + 1) {
                ++e;
                if (!g->null12 && !e->buffer.buffer)
                    break;
                e->queued &= ~(1u << which);
                buffers[used++] = e->buffer;
                ++i;
                ++item;
            }
            w->descriptorCount = used - start;
        } else
            w->pBufferInfo = &e->buffer;
        if (n == CHUNK || held == CHUNK || used == BUFFERS) {
            vkUpdateDescriptorSets(g->device, n, writes, 0, NULL);
            n = held = used = 0;
        }
    }
    if (n)
        vkUpdateDescriptorSets(g->device, n, writes, 0, NULL);
    r->queue[which].count = 0;
}

// Between the two calls the descriptors of a heap change without an open batch.
// The first one says whether that can be. It takes a set that submitted work
// may use at the same time, which has every element by now.
int black_resident_ahead12(Gpu *g, Resident12 *r, int on) {
    if (on)
        return g->ahead12 = r->copies == 1 && g->material && !r->maps[0] &&
                            (r->filled || !(r->classes[IMAGE_CLASS12].direct && g->null12));
    g->ahead12 = 0;
    // A class may have got its map only now, and a binding of it needs that.
    if (!r->maps[0] && r->queue[0].count)
        flush_resident12(g, r, 0);
    return 0;
}

// Writes through the heap name no object, so one barrier covers them all.
static int fence_resident12(Gpu *g) {
    CHECK(begin(g));
    g->wait_reads12 = 0;
    end_draw(g);
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT,
        .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                         0, 1, &barrier, 0, NULL, 0, NULL);
    g->resident_writes12 = g->resident_reads12 = g->tracked_writes12 = 0;
    g->general_reads12 = g->general_writes12 = 0;
    return VK_SUCCESS;
}

// D3D12 requires a barrier or a new command list between a write and its reader.
// So does one between a read and the write that follows it, which only has to
// wait, because reads leave nothing in the caches.
int black_resident_barrier12(Gpu *g, int writes, int reads) {
    if (!g)
        return VK_SUCCESS;
    ++g->order12;
    if (writes && (g->resident_writes12 || g->general_writes12))
        return fence_resident12(g);
    if (!reads || !(g->resident_reads12 || g->general_reads12))
        return VK_SUCCESS;
    g->resident_reads12 = g->general_reads12 = 0;
    // An open pass waits when it ends: copies and dispatches end it, and so does a draw that writes.
    g->wait_reads12 = 1;
    if (g->rendering)
        return VK_SUCCESS;
    CHECK(begin(g));
    settle_reads12(g);
    return VK_SUCCESS;
}

// The recorded state tells when shaders cannot read an image of the heap.
void black_surface_hide12(Gpu *g, Surface12 *s, int hidden) {
    if (!s)
        return;
    // A guest that changes the state of an image is about to use it.
    if (vacant12(s)) {
        s->claimed = 1;
        move_image12(g, s);
    }
    if (s->hidden == !!hidden)
        return;
    s->hidden = !!hidden;
    if (!hidden)
        move_image12(g, s);
    else if (s->reader < g->blind12)
        s->reader = g->blind12;
}

// Only the attached subresource stays in its depth layout. A shader
// can still read a different slice or level through the same heap.
static uint32_t attached_part12(const Gpu *g, const Surface12 *s) {
    const Target *t = g->draw_depth12 ? &g->draw_depth12->target : NULL;
    return t && t->whole == s ? t->slice * s->target.levels + t->mip : UINT32_MAX;
}

static int show_image12(Gpu *g, Surface12 *s) {
    if (s->hidden || vacant12(s) || selected_color12(g, s) || g->draw_depth12 == s)
        return VK_SUCCESS;
    const VkImageLayout want = shader_layout12(s);
    if (g->tiles.pending)
        flush_tile_target(g, &s->target);
    if (s->layers == 1 && !depth_parts12(s)) {
        if (s->target.layout == want)
            return VK_SUCCESS;
        if (s->usage & VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT) {
            CHECK(begin(g));
            end_draw(g);
            if (s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED)
                CHECK(initialize_mips12(g, s, 1, 0));
            transition_depth12(g, &s->target, dsv_range12(s), want);
            return VK_SUCCESS;
        }
        if ((s->usage & VK_IMAGE_USAGE_STORAGE_BIT) &&
            (s->missing_mips || s->target.layout == VK_IMAGE_LAYOUT_UNDEFINED))
            CHECK(initialize_mips12(g, s, s->missing_mips ? s->missing_mips : 1, 0));
        return prepare_image_access(g, &s->target, want, 1);
    }
    const uint32_t n = s->layers * s->target.levels;
    const uint32_t attached = attached_part12(g, s);
    uint32_t moved = 0;
    int uniform = !depth_image12(s);
    for (uint32_t i = 0; i < n; ++i) {
        moved += i != attached && s->layouts[i] != want;
        uniform &= s->layouts[i] == s->layouts[0];
    }
    if (!moved)
        return VK_SUCCESS;
    if (uniform) {
        CHECK(begin(g));
        end_draw(g);
        Target all = {.image = s->target.image, .layout = s->layouts[0], .levels = s->target.levels,
                      .attachment_layers = s->layers};
        VkImageMemoryBarrier barrier = image_transition(&all, want);
        vkCmdPipelineBarrier(g->cmd, image_stage(g, all.layout), image_stage(g, want), 0, 0, NULL, 0, NULL, 1,
                             &barrier);
        memset(s->layouts, (uint8_t)want, n);
        return VK_SUCCESS;
    }
    for (uint32_t i = 0; i < n; ++i)
        if (i != attached && s->layouts[i] != want) {
            uint32_t layer = i / s->target.levels, mip = i % s->target.levels;
            if (depth_parts12(s))
                CHECK(sample_depth_part12(g, s, layer, mip, want));
            else
                CHECK(prepare_transfer12(g, s, layer, mip, want, 1));
        }
    return VK_SUCCESS;
}

static int shown_image12(const Gpu *g, const Surface12 *s) {
    if (s->hidden || vacant12(s) || selected_color12(g, s) || g->draw_depth12 == s)
        return 1;
    const VkImageLayout want = shader_layout12(s);
    if (s->layers == 1 && !depth_parts12(s))
        return s->target.layout == want;
    const uint32_t attached = attached_part12(g, s);
    for (uint32_t i = 0; i < s->layers * s->target.levels; ++i)
        if (i != attached && s->layouts[i] != want)
            return 0;
    return 1;
}

// For tests: whether the short list leaves out any image that shaders can read.
// BLACK_CHECK_IMAGES12=1 ends the program then, and 2 only counts.
static void check_images12(const Gpu *g) {
    static int mode = -1;
    static uint32_t checks, forgotten;
    if (mode < 0) {
        const char *v = getenv("BLACK_CHECK_IMAGES12");
        mode = v ? atoi(v) : 0;
    }
    if (!mode)
        return;
    for (unsigned tier = 0; tier < 2; ++tier)
        for (uint32_t i = 0; i < g->resident_images12[tier].count; ++i)
            if (!shown_image12(g, g->resident_images12[tier].list[i])) {
                const Surface12 *s = g->resident_images12[tier].list[i];
                if (doubled12(++forgotten))
                    fprintf(stderr, "compat vk12 forgotten image count=%u format=%u usage=%x layers=%u layout=%u\n",
                            forgotten, s->format12, s->usage, s->layers, s->target.layout);
                if (mode == 1)
                    abort();
            }
    if (doubled12(++checks))
        fprintf(stderr, "compat vk12 image checks=%u forgotten=%u of %u\n", checks, forgotten,
                g->resident_images12[0].count + g->resident_images12[1].count);
}

// Few of the thousands of images that a heap names move between two draws.
static int show_moved12(Gpu *g) {
    for (uint32_t i = 0; i < g->moved_count12;) {
        Surface12 *s = g->moved_images12[i];
        CHECK(show_image12(g, s));
        // A target keeps its layout until something else is selected.
        if (!s->hidden && (selected_color12(g, s) || g->draw_depth12 == s || attached_part12(g, s) != UINT32_MAX))
            ++i;
        else
            settle_image12(g, s);
    }
    check_images12(g);
    return VK_SUCCESS;
}

static int show_images12(Gpu *g) {
    CHECK(begin(g));
    const int whole = trial_off12(TRIAL_MOVED12);
    for (unsigned tier = 0; tier < 2; ++tier) {
        if (g->resident_images12[tier].seen == g->resident_images12[tier].epoch)
            continue;
        if (!whole)
            CHECK(show_moved12(g));
        for (uint32_t i = 0; whole && i < g->resident_images12[tier].count; ++i)
            CHECK(show_image12(g, g->resident_images12[tier].list[i]));
        g->resident_images12[tier].seen = g->resident_images12[tier].epoch;
    }
    return g->tracked_writes12 ? fence_resident12(g) : VK_SUCCESS;
}

static int bind_resident12(Gpu *g, Resident12 *r, VkDescriptorSet *out) {
    if (r->batches[r->current] != g->batch) {
        // If there are several, one more than batches can wait, one of them is free.
        for (unsigned i = 0; i < r->copies && in_flight(g, r->batches[r->current]); ++i)
            r->current = (r->current + 1) % r->copies;
        r->batches[r->current] = g->batch;
        uint32_t kept = 0;
        for (uint32_t i = 0; i < r->garbage_count; ++i) {
            if (in_flight(g, r->garbage[i].batch))
                r->garbage[kept++] = r->garbage[i];
            else
                vkDestroyBufferView(g->device, r->garbage[i].view, NULL);
        }
        r->garbage_count = kept;
    }
    write_maps12(g, r, r->current);
    if (r->classes[IMAGE_CLASS12].direct && g->null12 && !(r->filled & 1u << r->current)) {
        fill_images12(g, r, r->current);
        r->filled |= 1u << r->current;
    }
    if (r->queue[r->current].count)
        flush_resident12(g, r, r->current);
    *out = r->sets[r->current];
    g->resident_reads12 = 1;
    return VK_SUCCESS;
}
