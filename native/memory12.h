#pragma once
#include "sparse12.h"

enum { DEFAULT12 = 1, UPLOAD12 = 2, READBACK12 = 3 };

typedef struct Heap12 {
    HostBuffer storage;
    struct Heap12 *next, **prev;
    struct Pool12 *pool;
    struct Heap12 *lower, *higher;
    VkDeviceSize offset, end;
    uint64_t batch;
    uint32_t lent; // How many geometry pages are a part of it.
    // Inclusive byte bounds while just one page bit is set.
    uint16_t upload_first, upload_last;
#ifdef BLACK_SSBO_DXIL
    Gpu *owner;
#endif
    int kind, initialize, retired, resident;
    uint32_t priority;
    VkAccessFlags access;
    // The value of Gpu.order12 when its earlier accesses were last waited for.
    uint64_t order;
    // Pages touched by independent uploads since the last ordered access.
    uint64_t upload_pages;
    Sparse12 *sparse;
} Heap12;

#include "pool12.h"

static void track_heap12(Heap12 **head, Heap12 *h) {
    h->prev = head;
    h->next = *head;
    if (*head)
        (*head)->prev = &h->next;
    *head = h;
}

#include "placed12.h"

static void free_heap12(Gpu *g, Heap12 *h) {
    free_storage12(g, h);
    free_sparse12(g, h->sparse);
    free(h);
}

static void collect_heaps12(Gpu *g, int all) {
    Heap12 *h;
    while ((h = g->retired_heaps12)) {
        g->retired_heaps12 = h->next;
        free_heap12(g, h);
    }
    while (all && (h = g->heaps12)) {
        g->heaps12 = h->next;
        free_heap12(g, h);
    }
}

// The draws mark the page, not the heap, which learns of them here.
static void return_heap12(Heap12 *h, uint64_t batch) {
    --h->lent;
    if (batch > h->batch)
        h->batch = batch;
}

// The draws of an upload buffer read its heap itself, from `at` on, instead of a
// copy. A heap that is not in the memory of the program still gets the bytes from
// it. `*fresh` is one if that has not happened yet.
int black_gpu_borrow_upload12(Gpu *g, uint32_t id, uint32_t capacity, uint32_t end, Heap12 *h,
                              uint64_t at, int *fresh) {
    if (!end || end > capacity || g->pending || !h || h->retired || h->kind != UPLOAD12 || !h->storage.mapped ||
        at > h->storage.size || capacity > h->storage.size - at || at + capacity > UINT32_MAX)
        return VK_ERROR_INITIALIZATION_FAILED;
    GeometryBuffer *b;
    CHECK(geometry_entry(g, id, &b));
    if (b->page && b->size != capacity)
        return VK_ERROR_INITIALIZATION_FAILED;
    b->wanted = open_batch(g);
    *fresh = !b->page || b->page->heap != h || b->page->offset != at;
    if (!*fresh)
        return VK_SUCCESS;
    Page *page = calloc(1, sizeof(*page));
    if (!page)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    if (b->page)
        drop_upload12(g, b);
    page->heap = h;
    page->offset = (uint32_t)at;
    page->storage.buffer = h->storage.buffer;
    page->storage.mapped = (uint8_t *)h->storage.mapped + at;
    ++h->lent;
    b->page = page;
    b->size = b->held = capacity;
    b->bind = 3;
    b->initialized = 1;
    b->content = b->version = ++g->geometry->version;
    return VK_SUCCESS;
}

static void end_loans12(Gpu *g, const Heap12 *h);

void black_heap_release12(Gpu *g, Heap12 *h) {
    ++g->draw_epoch;
    // Programs release the buffers of a heap first, which leaves nothing to look for.
    if (h->lent)
        end_loans12(g, h);
    if (h->resident)
        release_resident12(g, h);
    *h->prev = h->next;
    if (h->next)
        h->next->prev = h->prev;
    if (in_flight(g, h->batch) || ((h->resident || h->sparse) && !idle(g))) {
        h->retired = 1;
        track_heap12(&g->retired_heaps12, h);
    } else {
        free_heap12(g, h);
    }
}

static int storage12(Gpu *g, Heap12 *h, int type, VkDeviceSize size) {
    if (size > black_heap_limit12(g))
        return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    VkBufferUsageFlags usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    if (type == DEFAULT12)
        usage |= VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT;
    if (type != READBACK12)
        usage |= VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT |
                 VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT |
                 VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT;
    VkBufferCreateInfo buffer = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
                                 .size = size, .usage = usage};
    CHECK(vkCreateBuffer(g->device, &buffer, NULL, &h->storage.buffer));
    h->storage.size = size;
    return bind_pool12(g, h, type != DEFAULT12);
}

int black_heap_create12(Gpu *g, uint32_t kind, uint64_t size, int zero, Heap12 **out) {
    if (kind < DEFAULT12 || kind > READBACK12 || !size || size % 65536)
        return VK_ERROR_INITIALIZATION_FAILED;
    Heap12 *h = calloc(1, sizeof(*h));
    if (!h)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    int result = storage12(g, h, kind, size);
    if (result) {
        free_storage12(g, h);
        free(h);
        return result;
    }
#ifdef BLACK_SSBO_DXIL
    h->owner = g;
#endif
    h->kind = kind;
    h->initialize = zero && kind == DEFAULT12;
    if (kind == READBACK12)
        memset(h->storage.mapped, 0, size);
    track_heap12(&g->heaps12, h);
    *out = h;
    return VK_SUCCESS;
}

// NULL selects the software page table when the queue or alignment is unsuitable.
Heap12 *black_reserved_buffer12(Gpu *g, uint64_t size) {
    if (!g->sparse_buffer12)
        return NULL;
    Heap12 *h = calloc(1, sizeof(*h));
    if (!h)
        return NULL;
    VkBufferCreateInfo info = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, .size = size,
        .flags = VK_BUFFER_CREATE_SPARSE_BINDING_BIT | VK_BUFFER_CREATE_SPARSE_RESIDENCY_BIT,
        .usage = VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT |
            VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT | VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT |
            VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT |
            VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT | VK_BUFFER_USAGE_STORAGE_BUFFER_BIT};
    if (!vkCreateBuffer(g->device, &info, NULL, &h->storage.buffer)) {
        VkMemoryRequirements req;
        vkGetBufferMemoryRequirements(g->device, h->storage.buffer, &req);
        h->sparse = sparse_pages12(req, size / 65536, (VkExtent3D){65536, 1, 1});
    }
    if (!h->sparse) {
        free_storage12(g, h);
        free(h);
        return NULL;
    }
#ifdef BLACK_SSBO_DXIL
    h->owner = g;
#endif
    h->kind = DEFAULT12;
    h->storage.size = size;
    track_heap12(&g->heaps12, h);
    return h;
}

int black_bind_pages12(Gpu *g, Heap12 *h, Surface12 *image, const TileBind12 *changes, uint32_t count) {
    if (!h && !image)
        return VK_SUCCESS;
    return bind_pages12(g, h ? h->sparse : image->sparse, h ? h->storage.buffer : VK_NULL_HANDLE,
                        image, changes, count);
}

enum {
    IA_READ12 = VK_ACCESS_VERTEX_ATTRIBUTE_READ_BIT | VK_ACCESS_INDEX_READ_BIT,
    UAV_ACCESS12 = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT,
    HEAP_WRITE12 = VK_ACCESS_TRANSFER_WRITE_BIT | VK_ACCESS_SHADER_WRITE_BIT
};

static VkPipelineStageFlags stages12(VkAccessFlags access) {
    return (access & VK_ACCESS_INDIRECT_COMMAND_READ_BIT ? VK_PIPELINE_STAGE_DRAW_INDIRECT_BIT : 0) |
           (access & IA_READ12 ? VK_PIPELINE_STAGE_VERTEX_INPUT_BIT : 0) |
           (access & (UAV_ACCESS12 | VK_ACCESS_UNIFORM_READ_BIT) ? VK_PIPELINE_STAGE_ALL_COMMANDS_BIT : 0) |
           (access & (VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT)
                ? VK_PIPELINE_STAGE_TRANSFER_BIT : 0);
}

static void ordered_access12(Gpu *g, Heap12 *h, VkAccessFlags next, VkPipelineStageFlags wait) {
    h->upload_pages = 0;
    // Merging turns a buffer barrier into a memory barrier. The first
    // reader of a copy also waited for the other copies of older batches.
    const int read_copy = h->access == VK_ACCESS_TRANSFER_WRITE_BIT && h->kind == DEFAULT12 &&
                          !(next & HEAP_WRITE12) && !h->initialize && !wait;
    if (read_copy && h->batch < g->transfers_before12)
        h->access = 0;
    h->batch = g->batch;
    if (next & HEAP_WRITE12)
        g->tracked_writes12 = 1;
    if (g->rendering && (h->initialize || wait || (h->access && ((h->access | next) & HEAP_WRITE12))))
        end_draw(g);
    if (h->initialize) {
        vkCmdFillBuffer(g->cmd, h->storage.buffer, 0, VK_WHOLE_SIZE, 0);
        h->initialize = 0;
        h->access = VK_ACCESS_TRANSFER_WRITE_BIT;
    }
    if (h->access && ((h->access | next) & HEAP_WRITE12)) {
        // Once a write leaves the tracked state, all later readers need visibility.
        VkAccessFlags visible = next;
        if (h->kind == DEFAULT12) {
            visible |= IA_READ12 | VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_INDIRECT_COMMAND_READ_BIT |
                      VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_UNIFORM_READ_BIT;
        }
        VkBufferMemoryBarrier barrier = {
            .sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
            .srcAccessMask = h->access,
            .dstAccessMask = visible,
            .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
            .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
            .buffer = h->storage.buffer, .size = VK_WHOLE_SIZE};
        if (read_copy && merges_barriers()) {
            VkMemoryBarrier all = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                .srcAccessMask = h->access, .dstAccessMask = visible};
            vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, stages12(visible),
                                 0, 1, &all, 0, NULL, 0, NULL);
            g->transfers_before12 = g->batch;
        } else {
            vkCmdPipelineBarrier(g->cmd, stages12(h->access) | wait, stages12(visible),
                                 0, 0, NULL, 1, &barrier, 0, NULL);
        }
        h->order = g->order12;
    } else {
        if (!h->access)
            h->order = g->order12;
        if (wait)
            vkCmdPipelineBarrier(g->cmd, wait, stages12(next), 0, 0, NULL, 0, NULL, 0, NULL);
        next |= h->access;
    }
    h->access = next;
    if (h->kind == READBACK12)
        g->host_write12 = 1;
}

static void access12(Gpu *g, Heap12 *h, VkAccessFlags next) {
    ordered_access12(g, h, next, 0);
}

static int free_order12(void) {
    static int enabled = -1;
    if (enabled < 0) {
        const char *flag = getenv("BLACK_FREE_ORDER");
        enabled = !flag || strcmp(flag, "0");
    }
    return enabled;
}

// An access that the program itself asked for. D3D12 leaves shader accesses
// unordered until the program records a barrier, and a heap holds many
// buffers, so waiting for its last user would put independent work in line.
static void shader_access12(Gpu *g, Heap12 *h, VkAccessFlags next) {
    const VkAccessFlags shaders = UAV_ACCESS12 | IA_READ12 | VK_ACCESS_UNIFORM_READ_BIT |
                                  VK_ACCESS_INDIRECT_COMMAND_READ_BIT;
    if (!free_order12()) {
        access12(g, h, next);
        return;
    }
    if (h->initialize || !h->access || h->order != g->order12 || ((h->access | next) & ~shaders)) {
        const int writes = g->tracked_writes12;
        const int filled = h->initialize;
        access12(g, h, next);
        if (!filled)
            g->tracked_writes12 = writes;
    } else {
        h->batch = g->batch;
        h->access |= next;
        if (h->kind == READBACK12 && (next & HEAP_WRITE12))
            g->host_write12 = 1;
    }
    // Readers through the descriptor heap wait for the next barrier too.
    if (next & HEAP_WRITE12)
        g->resident_writes12 = 1;
}

int black_heap_immediate12(Gpu *g, Heap12 *dst, uint64_t offset, const void *data,
                           uint32_t size, uint32_t mode) {
    if (!dst || dst->retired || dst->kind == UPLOAD12 || !data || !size || size > 65536 ||
        offset % 4 || size % 4 || offset > dst->storage.size || size > dst->storage.size - offset ||
        mode > 2 || (mode && size != 4))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    Upload *u = NULL;
    // Adreno can allocate driver memory for each update, even for one word.
    // Share the batch's upload pages and fall back to inline data under pressure.
    if (g->stage_immediate12 && !trial_off12(TRIAL_STAGE12)) {
        int rc = material(g);
        if (!rc)
            rc = upload_space(g, size, 4, &u);
        if (rc && rc != VK_ERROR_OUT_OF_HOST_MEMORY && rc != VK_ERROR_OUT_OF_DEVICE_MEMORY &&
            rc != VK_ERROR_TOO_MANY_OBJECTS && rc != VK_ERROR_FEATURE_NOT_PRESENT && rc != VK_ERROR_MEMORY_MAP_FAILED)
            return rc;
    }
    // Portable transfer writes conservatively retire earlier work for both marker modes.
    ordered_access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT, mode ? VK_PIPELINE_STAGE_ALL_COMMANDS_BIT : 0);
    g->stats.frame.upload_bytes += size;
    if (u) {
        // The coherent page stays with this batch until its fence completes.
        memcpy((uint8_t *)u->staging.mapped + u->cursor, data, size);
        VkBufferCopy copy = {u->cursor, offset, size};
        u->cursor += size;
        vkCmdCopyBuffer(g->cmd, u->staging.buffer, dst->storage.buffer, 1, &copy);
    } else {
        vkCmdUpdateBuffer(g->cmd, dst->storage.buffer, offset, size, data);
    }
    if (mode == 1)
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                             0, 0, NULL, 0, NULL, 0, NULL);
    return VK_SUCCESS;
}

typedef struct {
    uint32_t start, count, width, min, max, strip;
} Indices12;

int black_heap_input12(Gpu *g, Heap12 *h, uint32_t slot, uint32_t start, uint32_t end,
                       const Indices12 *indices) {
    if (!h || h->retired || h->kind != DEFAULT12 || start >= end || end > h->storage.size ||
        slot > STREAMS || (slot == STREAMS) != (indices != NULL))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(ensure_geometry(g));
    CHECK(begin(g));
    access12(g, h, IA_READ12);
    struct Geometry *geo = g->geometry;
    geo->local[slot].begin = 0;
    geo->local[slot].page.offset = start;
    geo->local[slot].page.storage.buffer = h->storage.buffer;
    geo->local[slot].buffer = (GeometryBuffer){
        .page = &geo->local[slot].page, .size = end - start, .bind = indices ? 2u : 1u, .initialized = 1};
    if (indices)
        geo->local_indices = (IndexRange){0, indices->start, indices->count, indices->width,
                                          indices->min, indices->max, indices->strip, 0};
    return VK_SUCCESS;
}

// Uploads to separate pages can proceed independently. Within a single
// page, also admit writes outside the span of all outstanding writes.
// Aliased page bits can only enlarge that span. Once several bits are set,
// a repeated bit takes the ordinary path and orders the entire heap.
static void upload_dest12(Gpu *g, Heap12 *h, uint64_t to, uint64_t len) {
    // On MoltenVK the barriers are also costly for direct readback copies.
    // Keep them on native Vulkan where removing them hurt tail latency.
    if ((h->kind != DEFAULT12 && !g->portability) || h->sparse ||
        (to >> 16) != ((to + len - 1) >> 16) || trial_off12(TRIAL_PAGES12)) {
        access12(g, h, VK_ACCESS_TRANSFER_WRITE_BIT);
        return;
    }
    uint64_t bit = UINT64_C(1) << ((to >> 16) & 63);
    uint16_t first = (uint16_t)to, last = (uint16_t)(to + len - 1);
    // On readback heaps the first access also requests host visibility at submission.
    if (h->upload_pages && h->batch == g->batch && h->access == VK_ACCESS_TRANSFER_WRITE_BIT &&
        !h->initialize && g->tracked_writes12 && h->order + 1 == g->order12) {
        if (!(h->upload_pages & bit)) {
            h->upload_pages |= bit;
            h->order = g->order12;
            return;
        }
        if (h->upload_pages == bit && (last < h->upload_first || first > h->upload_last)) {
            if (last < h->upload_first)
                h->upload_first = first;
            else
                h->upload_last = last;
            h->order = g->order12;
            return;
        }
    }
    access12(g, h, VK_ACCESS_TRANSFER_WRITE_BIT);
    h->upload_pages = bit;
    h->upload_first = first;
    h->upload_last = last;
}

int black_heap_copy12(Gpu *g, Heap12 *dst, uint64_t to, Heap12 *src, uint64_t from,
                      uint64_t len, const void *upload) {
    if (!len || dst->kind == UPLOAD12 || src->kind == READBACK12 ||
        from > src->storage.size || len > src->storage.size - from ||
        to > dst->storage.size || len > dst->storage.size - to ||
        (src == dst && from < to + len && to < from + len) ||
        (src->kind == UPLOAD12 && !upload))
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    if (src->kind == UPLOAD12) {
        g->stats.frame.upload_bytes += len;
        if ((uint8_t *)src->storage.mapped + from != upload)
            memcpy((uint8_t *)src->storage.mapped + from, upload, len);
    }
    if (src == dst) {
        access12(g, src, VK_ACCESS_TRANSFER_READ_BIT | VK_ACCESS_TRANSFER_WRITE_BIT);
    } else {
        access12(g, src, VK_ACCESS_TRANSFER_READ_BIT);
        if (len == dst->storage.size)
            dst->initialize = 0;
        if (src->kind == UPLOAD12)
            upload_dest12(g, dst, to, len);
        else
            access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT);
    }
    VkBufferCopy region = {.srcOffset = from, .dstOffset = to, .size = len};
    ++g->stats.frame.buffer_copies;
    vkCmdCopyBuffer(g->cmd, src->storage.buffer, dst->storage.buffer, 1, &region);
    return VK_SUCCESS;
}

int black_heap_used12(const Heap12 *h) { return h->batch != 0; }

// The caller has waited for all old writes. Uploads keep their guest bytes.
int black_heap_preserve12(Gpu *g, Heap12 *dst, uint64_t offset, Heap12 *src) {
    if (!black_heap_used12(src))
        return VK_SUCCESS;
    if (dst->kind == READBACK12) {
        memcpy((uint8_t *)dst->storage.mapped + offset, src->storage.mapped, src->storage.size);
        return VK_SUCCESS;
    }
    return black_heap_copy12(g, dst, offset, src, 0, src->storage.size, NULL);
}

int black_zero_page12(Gpu *g, Heap12 *dst, uint64_t to, uint64_t len) {
    if (!dst || !len || to > dst->storage.size || len > dst->storage.size - to)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!g->zero_tile12)
        CHECK(black_heap_create12(g, DEFAULT12, 65536, 1, &g->zero_tile12));
    return black_heap_copy12(g, dst, to, g->zero_tile12, 0, len, NULL);
}

static int prepare_transfer12(Gpu *g, Surface12 *s, uint32_t layer, uint32_t mip,
                              VkImageLayout layout, int disjoint) {
    if (s && depth_image12(s)) {
        CHECK(begin(g));
        end_draw(g);
        if (depth_parts12(s)) {
            Target part = {.whole = s, .image = s->target.image, .slice = layer, .mip = mip};
            VkImageSubresourceRange range = dsv_range12(s);
            range.baseArrayLayer = layer;
            range.baseMipLevel = mip;
            depth_window12(&part);
            transition_depth12(g, &part, range, layout);
        } else {
            transition_depth12(g, &s->target, dsv_range12(s), layout);
        }
        return VK_SUCCESS;
    }
    if (!s || s->layers == 1)
        return prepare_image_access(g, s ? &s->target : g->current, layout, disjoint);
    uint8_t *state = &s->layouts[layer * s->target.levels + mip];
    Target selected = {.image = s->target.image, .layout = *state, .levels = 1};
    CHECK(prepare_image_range(g, &selected, layout, disjoint, layer, mip));
    *state = (uint8_t)layout;
    move_image12(g, s);
    return VK_SUCCESS;
}

static int initialize_mips12(Gpu *g, Surface12 *s, uint32_t missing, uint32_t layer);

#include "bc12.h"

static int heap_texture12(Gpu *g, Surface12 *s, uint32_t subresource, TexelBlock block,
                          Heap12 *h, uint64_t offset, uint32_t pitch, const void *upload) {
    Target *target = s ? &s->target : g->current;
    if (!target->image || !h || h->retired)
        return VK_ERROR_INITIALIZATION_FAILED;
    uint32_t layer = 0, mip = subresource;
    VkImageLayout layout = target->layout;
    if (s && (s->layers > 1 || depth_parts12(s))) {
        layer = subresource / s->target.levels;
        mip = subresource % s->target.levels;
        layout = s->layouts[subresource];
    }
    VkExtent3D extent = s ? s->extent : g->extent;
    extent.width = mip_size(extent.width, mip);
    extent.height = mip_size(extent.height, mip);
    extent.depth = mip_size(extent.depth, mip);
    VkBufferImageCopy copy;
    CHECK(placed(&h->storage, offset, pitch, extent, block, &copy));
    if (s && s->bc) {
        if (h->kind == UPLOAD12 && upload)
            return upload_bc12(g, s, subresource, (VkOffset3D){0}, extent, upload, pitch,
                               (size_t)pitch * blocks(extent.height, 4));
        if (h->kind == READBACK12 && !upload)
            return read_bc12(g, s, subresource, (VkOffset3D){0}, extent, h, offset, pitch,
                             blocks(extent.height, 4));
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    if (s && s->format == VK_FORMAT_D32_SFLOAT)
        copy.imageSubresource.aspectMask = VK_IMAGE_ASPECT_DEPTH_BIT;
    copy.imageSubresource.mipLevel = mip;
    copy.imageSubresource.baseArrayLayer = layer + target->slice;
    uint32_t missing = s ? s->missing_mips & (1u << mip) : 0;
    if (h->kind == UPLOAD12 && upload) {
        CHECK(prepare_transfer12(g, s, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, missing != 0));
        g->stats.frame.upload_bytes += (size_t)blocks(extent.width, block.dim) * block.bytes *
                                       blocks(extent.height, block.dim) * extent.depth;
        if ((uint8_t *)h->storage.mapped + offset != upload)
            copy_rows((uint8_t *)h->storage.mapped + offset, upload, 0, pitch, extent, block);
        access12(g, h, VK_ACCESS_TRANSFER_READ_BIT);
        vkCmdCopyBufferToImage(g->cmd, h->storage.buffer, target->image,
                               VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
        if (missing)
            s->missing_mips &= ~missing;
    } else if (h->kind == READBACK12 && !upload && (s || layout != VK_IMAGE_LAYOUT_UNDEFINED)) {
        if (missing || layout == VK_IMAGE_LAYOUT_UNDEFINED)
            CHECK(initialize_mips12(g, s, 1u << mip, layer));
        CHECK(prepare_transfer12(g, s, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, 1));
        access12(g, h, VK_ACCESS_TRANSFER_WRITE_BIT);
        ++g->stats.frame.full_copies;
        vkCmdCopyImageToBuffer(g->cmd, target->image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                               h->storage.buffer, 1, &copy);
    } else {
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    return VK_SUCCESS;
}

int black_heap_texture12(Gpu *g, Heap12 *h, uint64_t offset, uint32_t pitch, const void *upload) {
    return heap_texture12(g, NULL, 0, (TexelBlock){4, 1}, h, offset, pitch, upload);
}

// The caller knows that the batch which wrote the range has completed.
int black_heap_settled12(const Heap12 *h, uint64_t offset, void *dst, size_t len) {
    if (!dst || h->kind != READBACK12 || offset > h->storage.size || len > h->storage.size - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    // A placed readback is already at the destination. Keep the same
    // completion, range and access checks on both paths.
    const uint8_t *src = (const uint8_t *)h->storage.mapped + offset;
    if (dst != src)
        memcpy(dst, src, len);
    return VK_SUCCESS;
}

int black_heap_read12(Gpu *g, Heap12 *h, uint64_t offset, void *dst, size_t len) {
    return g->pending ? VK_ERROR_INITIALIZATION_FAILED : black_heap_settled12(h, offset, dst, len);
}

int black_heap_clear12(Gpu *g, Heap12 *dst, uint64_t offset, uint64_t size,
                       const uint32_t *values, uint32_t words) {
    if (!dst || dst->retired || dst->kind != DEFAULT12 || !values || !words || words > 4 ||
        !size || (offset | size) % 4 || offset > dst->storage.size || size > dst->storage.size - offset)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT);
    if (words == 1) {
        vkCmdFillBuffer(g->cmd, dst->storage.buffer, offset, size, values[0]);
    } else {
        uint32_t block[3072];
        for (unsigned i = 0; i < 3072; ++i)
            block[i] = values[i % words];
        while (size) {
            size_t chunk = size < sizeof(block) ? size : sizeof(block);
            vkCmdUpdateBuffer(g->cmd, dst->storage.buffer, offset, chunk, block);
            size -= chunk;
            offset += chunk;
        }
    }
    return VK_SUCCESS;
}
