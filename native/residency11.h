#pragma once

// Only an actual allocation failure after pool and fence reuse may evict
// images. A separate pool keeps the open batch (and any render pass) intact.
// Copy only completed contents. On failure the original image stays usable.
enum { SPILL_REGIONS11 = 32 };
typedef struct {
    VkCommandPool pool;
    VkCommandBuffer cmd;
    VkFence fence;
    HostBuffer buffer;
    uint64_t reads, bytes, wait_ns;
    uint64_t host_reads, host_bytes;
    int host_ready, host_failed;
    VkBufferImageCopy regions[SPILL_REGIONS11];
    uint32_t next, count;
} Spill11;

static int open_spill11(Gpu *g, Spill11 *s, const Resource *r) {
    VkCommandPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .queueFamilyIndex = g->adapter->family, .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT};
    CHECK(vkCreateCommandPool(g->device, &info, NULL, &s->pool));
    CHECK(pool_buffer12(g->device, s->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, &s->cmd));
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    CHECK(vkCreateFence(g->device, &fence, NULL, &s->fence));
#ifdef VK_EXT_host_image_copy
    if (r->host_transfer11 && g->host_read11) {
        s->buffer.size = 2u << 20;
        s->buffer.mapped = malloc(s->buffer.size);
        if (s->buffer.mapped)
            return VK_SUCCESS;
    }
#else
    (void)r;
#endif
    return read_buffer(g, &s->buffer, 2u << 20, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
}

static void close_spill11(Gpu *g, Spill11 *s) {
    if (s->fence) {
        await_fence12(g->driver12, s->fence);
        vkDestroyFence(g->device, s->fence, NULL);
    }
    if (s->pool)
        vkDestroyCommandPool(g->device, s->pool, NULL);
    if (s->buffer.buffer)
        free_host_buffer(g, &s->buffer);
    else
        free(s->buffer.mapped);
}

// Grow only out of memory already released by this eviction pass. Keep
// the smaller allocation until its replacement is mapped successfully.
static int grow_spill11(Gpu *g, Spill11 *s) {
    if (!s->buffer.buffer)
        return VK_SUCCESS; // CPU copies can keep using the smaller workspace.
    HostBuffer large = {0};
    int rc = read_buffer(g, &large, 8u << 20, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
    if (rc == VK_SUCCESS) {
        free_host_buffer(g, &s->buffer);
        s->buffer = large;
    } else if (large.buffer) {
        free_host_buffer(g, &large);
    }
    return rc == VK_ERROR_OUT_OF_HOST_MEMORY || rc == VK_ERROR_OUT_OF_DEVICE_MEMORY ||
           rc == VK_ERROR_TOO_MANY_OBJECTS || rc == VK_ERROR_MEMORY_MAP_FAILED ? VK_SUCCESS : rc;
}

static int begin_spill11(Gpu *g, Spill11 *s) {
    VkCommandBufferBeginInfo start = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                      .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    CHECK(vkResetCommandPool(g->device, s->pool, 0));
    CHECK(vkResetFences(g->device, 1, &s->fence));
    return vkBeginCommandBuffer(s->cmd, &start);
}

static int submit_spill11(Gpu *g, Spill11 *s) {
    CHECK(vkEndCommandBuffer(s->cmd));
    VkSubmitInfo submit = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
                           .commandBufferCount = 1, .pCommandBuffers = &s->cmd};
    int64_t start_ns = ledger_on() ? gpu_clock_ns() : 0;
    CHECK(submit_queue12(g->driver12, g->queue, &submit, s->fence));
    CHECK(wait_fence12(g->driver12, g->device, s->fence, UINT64_MAX));
    if (start_ns)
        s->wait_ns += gpu_clock_ns() - start_ns;
    ++s->reads;
    return VK_SUCCESS;
}

#ifdef VK_EXT_host_image_copy
static int host_regions11(Gpu *g, const Resource *r, Spill11 *s, const VkBufferImageCopy *regions,
                          uint32_t count) {
    if (!s->host_ready) {
        // Completion alone does not make device writes visible to the host.
        // All candidates predate this eviction pass. Its only queue work
        // after this point reads other images into scratch.
        CHECK(begin_spill11(g, s));
        VkMemoryBarrier host = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
            .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
        vkCmdPipelineBarrier(s->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_HOST_BIT,
                             0, 1, &host, 0, NULL, 0, NULL);
        CHECK(submit_spill11(g, s));
        s->host_ready = 1;
    }
    VkImageToMemoryCopyEXT copies[SPILL_REGIONS11];
    uint32_t dim = sample_formats[r->key.format].block.dim;
    size_t total = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const VkBufferImageCopy *part = &regions[i];
        copies[i] = (VkImageToMemoryCopyEXT){.sType = VK_STRUCTURE_TYPE_IMAGE_TO_MEMORY_COPY_EXT,
            .pHostPointer = (uint8_t *)s->buffer.mapped + part->bufferOffset,
            .imageSubresource = part->imageSubresource, .imageOffset = part->imageOffset,
            .imageExtent = part->imageExtent};
        total += (size_t)blocks(part->imageExtent.width, dim) * blocks(part->imageExtent.height, dim) *
                 part->imageExtent.depth * r->block_bytes;
    }
    VkCopyImageToMemoryInfoEXT info = {.sType = VK_STRUCTURE_TYPE_COPY_IMAGE_TO_MEMORY_INFO_EXT,
        .srcImage = r->image, .srcImageLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        .regionCount = count, .pRegions = copies};
    int rc = g->host_read11(g->device, &info);
    if (!rc) {
        ++s->host_reads;
        s->host_bytes += total;
    }
    return rc;
}
#endif

static int read_regions11(Gpu *g, const Resource *r, Spill11 *s, const VkBufferImageCopy *regions,
                          uint32_t count) {
#ifdef VK_EXT_host_image_copy
    if (r->host_transfer11 && g->host_read11 && !s->host_failed) {
        int rc = host_regions11(g, r, s, regions, count);
        if (!s->host_ready || (rc != VK_ERROR_OUT_OF_HOST_MEMORY && rc != VK_ERROR_OUT_OF_DEVICE_MEMORY))
            return rc;
        // Repeat every region of the failed call. No partial data is used.
        s->host_failed = 1;
    }
    if (!s->buffer.buffer) {
        size_t size = s->buffer.size;
        free(s->buffer.mapped);
        s->buffer = (HostBuffer){0};
        CHECK(read_buffer(g, &s->buffer, size, VK_BUFFER_USAGE_TRANSFER_DST_BIT));
    }
#endif
    CHECK(begin_spill11(g, s));
    VkImageMemoryBarrier turns[SPILL_REGIONS11];
    for (uint32_t i = 0; i < count; ++i) {
        VkImageSubresourceLayers sub = regions[i].imageSubresource;
        turns[i] = copy_transition(r, sub.baseArrayLayer, 1, sub.mipLevel, 1, 0, 0);
        turns[i].srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT | VK_ACCESS_MEMORY_READ_BIT;
    }
    vkCmdPipelineBarrier(s->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 0, NULL, count, turns);
    vkCmdCopyImageToBuffer(s->cmd, r->image, turns[0].newLayout, s->buffer.buffer, count, regions);
    for (uint32_t i = 0; i < count; ++i) {
        turns[i].oldLayout = turns[i].newLayout;
        turns[i].newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
        turns[i].srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
        turns[i].dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    }
    VkMemoryBarrier host = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
    vkCmdPipelineBarrier(s->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         g->adapter->shader_stages | VK_PIPELINE_STAGE_HOST_BIT,
                         0, 1, &host, 0, NULL, count, turns);
    return submit_spill11(g, s);
}

// Gather a prefix in exactly the order used by save_image11. Leave holes
// untouched, including their layouts. Never step over a large level that
// must be copied in bands. Each level still gets its own restore packet.
static int read_levels11(Gpu *g, const Resource *r, Spill11 *s, uint32_t layer, uint32_t level) {
    uint32_t dim = sample_formats[r->key.format].block.dim;
    size_t at = 0, align = r->block_bytes < 4 ? 4 : r->block_bytes;
    s->count = s->next = 0;
    for (uint32_t i = layer; i < r->key.layers; ++i) {
        uint32_t mask = uploaded_mask(r, i) & (i == layer ? UINT32_MAX << level : UINT32_MAX);
        for (; mask; mask &= mask - 1) {
            uint32_t mip = __builtin_ctz(mask);
            uint32_t w = mip_size(r->width, mip), h = mip_size(r->height, mip);
            uint32_t d = mip_size(r->key.depth, mip);
            size_t bytes = (size_t)blocks(w, dim) * blocks(h, dim) * d * r->block_bytes;
            at = (at + align - 1) & ~(align - 1);
            if (at > s->buffer.size || bytes > s->buffer.size - at)
                goto full;
            s->regions[s->count++] = (VkBufferImageCopy){
                .bufferOffset = at, .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, i, 1},
                .imageExtent = {w, h, d}};
            at += bytes;
            s->bytes += bytes;
            if (s->count == SPILL_REGIONS11)
                goto full;
        }
    }
full:
    return read_regions11(g, r, s, s->regions, s->count);
}

// Preserve exactly the written subresources. For volumes copy as many
// complete Z slices as fit, or one part of a single slice if necessary.
static int pack_level11(Gpu *g, const Resource *r, Spill11 *s, uint32_t layer, uint32_t level,
                        uint8_t **dst, uint8_t *end) {
    uint32_t w = mip_size(r->width, level), h = mip_size(r->height, level);
    uint32_t d = mip_size(r->key.depth, level), dim = sample_formats[r->key.format].block.dim;
    size_t row = (size_t)blocks(w, dim) * r->block_bytes, plane = row * blocks(h, dim);
    if (plane * d > (64u << 20) || row > s->buffer.size)
        return VK_INCOMPLETE; // The regular upload path must be able to restore this level.
    if (plane * d <= s->buffer.size) {
        if (s->next == s->count)
            CHECK(read_levels11(g, r, s, layer, level));
        const VkBufferImageCopy *part = &s->regions[s->next++];
        const uint8_t *data = (const uint8_t *)s->buffer.mapped + part->bufferOffset;
        return pack_content11(dst, end, data, plane * d, r->block_bytes, 1) ? VK_SUCCESS : VK_INCOMPLETE;
    }
    uint32_t step = (uint32_t)(s->buffer.size / row) * dim;
    uint32_t slices = plane > s->buffer.size ? 1 : (uint32_t)(s->buffer.size / plane);
    for (uint32_t z = 0; z < d; z += slices) {
        uint32_t depth = d - z < slices ? d - z : slices;
        for (uint32_t y = 0; y < h; y += step) {
            uint32_t height = h - y < step ? h - y : step;
            VkBufferImageCopy part = {
                .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, level, layer, 1},
                .imageOffset = {0, (int32_t)y, (int32_t)z}, .imageExtent = {w, height, depth}};
            CHECK(read_regions11(g, r, s, &part, 1));
            size_t bytes = row * blocks(height, dim) * depth;
            s->bytes += bytes;
            if (!pack_content11(dst, end, s->buffer.mapped, bytes, r->block_bytes, 1))
                return VK_INCOMPLETE;
        }
    }
    return VK_SUCCESS;
}

static int save_image11(Gpu *g, Spill11 *s, const Resource *r, Resource *cold) {
    s->next = s->count = 0;
    size_t limit = r->bytes - r->bytes / 4;
    if (limit > (16u << 20))
        limit = 16u << 20;
    *cold = (Resource){.key = r->key, .source = r->source, .format = r->format,
                      .width = r->width, .height = r->height, .levels = r->levels,
                      .block_bytes = r->block_bytes, .examined11 = r->changed, .changed = r->changed};
    for (uint32_t layer = 0; layer < r->key.layers; ++layer) {
        uint32_t mask = uploaded_mask(r, layer);
        for (; mask; mask &= mask - 1) {
            uint32_t level = __builtin_ctz(mask);
            if (limit - cold->bytes <= sizeof(PackedLayer11))
                return VK_INCOMPLETE;
            size_t capacity = limit - cold->bytes;
            // Small tail mips must not reserve the rest of a large array's
            // allowance each. A single chunk can always fall back to a
            // literal. Tiny run-only levels need at most one header per block.
            size_t raw = packed_span11(r, level, 1);
            size_t bound = sizeof(PackedLayer11) + raw +
                           sizeof(uint32_t) * (raw < MIN_DICTIONARY11 ? raw / r->block_bytes : 1);
            if (raw <= s->buffer.size && bound < capacity)
                capacity = bound;
            PackedLayer11 *p = malloc(capacity);
            if (!p)
                return VK_ERROR_OUT_OF_HOST_MEMORY;
            uint8_t *dst = p->data;
            int rc = pack_level11(g, r, s, layer, level, &dst, (uint8_t *)p + capacity);
            size_t length = dst - p->data;
            PackedLayer11 *fit = rc ? NULL : realloc(p, sizeof(*p) + length);
            if (!fit) {
                free(p);
                return rc ? rc : VK_ERROR_OUT_OF_HOST_MEMORY;
            }
            fit->length = (uint32_t)length;
            fit->refs = 1;
            fit->slot = UINT16_MAX;
            fit->base = layer * r->levels + level;
            fit->count = 1;
            fit->previous = cold->packed11;
            cold->packed11 = fit;
            cold->bytes += sizeof(*p) + length;
        }
    }
    return cold->packed11 ? VK_SUCCESS : VK_INCOMPLETE;
}

static int names_image11(const struct Material *m, const uint32_t *ids, uint32_t count, uint32_t id) {
    for (uint32_t i = 0; i < count; ++i) {
        if (ids[i] >= m->count)
            continue;
        const Resource *r = &m->objects[ids[i]];
        if (ids[i] == id || (r->key.kind == MIP_ALIAS && r->source == id))
            return 1;
    }
    return 0;
}

static int unbound_image11(const Gpu *g, uint32_t id) {
    const struct Material *m = g->material;
    const Resource *r = &m->objects[id];
    if (id == g->target_id11 ||
        names_image11(m, m->pins11, m->pin_count11, id) ||
        (m->active && m->bound && names_image11(m, m->bound->ids, m->active->slots, id)))
        return 0;
    for (unsigned i = 0; i < g->colors11.count; ++i)
        if (g->colors11.ids[i] == id)
            return 0;
    for (unsigned i = 0; i < g->late_count11; ++i)
        if (g->late_colors11[i].id == id)
            return 0;
    for (unsigned i = 0; i < MAX_COLORS11 && g->rendering11[i]; ++i)
        if (g->rendering11[i]->image == r->image)
            return 0;
    return 1;
}

static int idle_image11(const Gpu *g, uint32_t id) {
    const Resource *r = &g->material->objects[id];
    return r->serial && r->key.kind == SAMPLED_TEXTURE && r->source == id && r->image && r->memory &&
           !r->pending_image11 && r->bytes >= (1u << 20) && r->changed && r->examined11 != r->changed &&
           packable_block11(r->block_bytes) && r->referenced && r->referenced < g->batch &&
           g->batch - r->referenced >= 8 && !in_flight(g, r->referenced) && unbound_image11(g, id);
}

// A view can be created long before the first command that needs its
// backing. Leave this frame's new allocations alone, including the other
// inputs of an operation currently preparing views.
static int unused_image11(const Gpu *g, uint32_t id) {
    const Resource *r = &g->material->objects[id];
    return r->serial && r->key.kind == SAMPLED_TEXTURE && r->source == id && r->image && r->memory &&
           r->view && !r->pending_image11 && !r->packed11 && r->bytes >= (1u << 20) &&
           (r->attachment || r->key.storage) && r->key.layers == 1 && !r->key.depth &&
           !r->initialized && !r->uploaded[0] && !r->referenced && r->acquired_frame11 < g->frames &&
           unbound_image11(g, id);
}

// Save builds a private chain newest first. Intern it only after every read
// succeeded, starting with the oldest level so matching prefixes can share.
// Keep cold.bytes logical for restore and charge only the new links.
static size_t adopt_snapshot11(struct Material *m, Resource *cold) {
    PackedLayer11 *levels = NULL;
    while (cold->packed11) {
        PackedLayer11 *p = cold->packed11;
        cold->packed11 = p->previous;
        p->previous = levels;
        levels = p;
    }
    size_t charge = cold->bytes;
    while (levels) {
        PackedLayer11 *p = levels;
        levels = p->previous;
        p->previous = cold->packed11;
        int found;
        PackedLayer11 **slot = packed_slot11(m, p, &found);
        if (found)
            charge -= sizeof(*p) + p->length;
        cold->packed11 = adopt_packed11(m, p, slot, found);
    }
    return charge;
}

// Replace the Vulkan handles only after the complete snapshot fits. Advance
// descriptor generations for the source and its live aliases together. A
// stale view from an earlier use of the same ID must never become valid again.
static void evict_image11(Gpu *g, Resource *r, Resource cold) {
    struct Material *m = g->material;
    cold.serial = ++m->serial;
    for (uint32_t i = 0; i < m->count; ++i) {
        Resource *v = &m->objects[i];
        if (v->key.kind != MIP_ALIAS || v->source != r->source || v->serial < r->serial)
            continue;
        v->view = VK_NULL_HANDLE;
        v->pending_image11 = cold.pending_image11 ? cold.pending_image11 : cold.bytes;
        v->serial = ++m->serial;
    }
    m->kept11 = NULL;
    size_t charge = adopt_snapshot11(m, &cold);
    m->evicted_bytes11 += r->bytes - charge;
    ++m->evictions11;
    destroy_resource(g, r);
    *r = cold;
    m->bytes += charge;
}

static int idle_clear11(const Gpu *g, uint32_t id) {
    const Resource *r = &g->material->objects[id];
    return r->attachment && r->attachment->plain11 && r->levels == 1 && r->key.layers == 1 &&
           r->initialized == 1 && idle_image11(g, id);
}

// Create the replacement image before letting go of the old one. The
// clear itself is replayed only after the new image gets memory and views.
static int park_image11(Gpu *g, Resource *r, VkDeviceMemory *reuse) {
    int cleared = r->attachment && r->attachment->plain11;
    Resource cold = {.key = r->key, .source = r->source, .format = r->format,
                     .width = r->width, .height = r->height, .levels = r->levels,
                     .block_bytes = r->block_bytes, .changed = r->changed, .range = r->range,
                     .pending_image11 = r->bytes};
    CHECK(texture_image11(g, &cold));
    if (r->attachment) {
        int rc = track_targets11(&cold);
        if (rc != VK_SUCCESS) {
            vkDestroyImage(g->device, cold.image, NULL);
            return rc;
        }
        cold.attachment->plain11 = cleared;
        cold.attachment->clear_color11 = r->attachment->clear_color11;
    }
    if (reuse) {
        *reuse = r->memory;
        r->memory = VK_NULL_HANDLE;
        ++g->material->reused_images11;
        g->material->reused_bytes11 += r->reusable11;
    }
    evict_image11(g, r, cold);
    if (cleared)
        ++g->material->parked_clears11;
    else
        ++g->material->parked_unused11;
    return VK_SUCCESS;
}

// On an allocation miss prefer unused targets to completed plain clears.
// The old views and image are destroyed before the new bind at offset zero.
static int reuse_idle11(Gpu *g, VkDeviceSize size, uint32_t type, VkDeviceMemory *out) {
    struct Material *m = g->material;
    for (unsigned clear = 0; clear < 2; ++clear) {
        for (unsigned i = 0; i < sizeof(m->idle_candidates11[0]) / sizeof(uint32_t); ++i) {
            uint32_t id = m->idle_candidates11[clear][i] - 1;
            if (id >= m->count)
                continue;
            Resource *r = &m->objects[id];
            if (r->reusable11 != size || r->memory_type11 != type ||
                !(clear ? idle_clear11(g, id) : unused_image11(g, id)))
                continue;
            int rc = park_image11(g, r, out);
            return rc == VK_ERROR_OUT_OF_HOST_MEMORY || rc == VK_ERROR_OUT_OF_DEVICE_MEMORY ? VK_SUCCESS : rc;
        }
    }
    return VK_SUCCESS;
}

// A scene can reserve targets which never receive a single command.
// Scan a bounded slice and return at most one such allocation per turn.
// This needs no GPU copy or wait. A failed replacement keeps the original.
static void age_unused11(Gpu *g) {
    struct Material *m = g->material;
    if (m->bytes < (512u << 20))
        return;
    for (uint32_t i = 0; i < 128 && i < m->count; ++i) {
        if (m->unused_cursor11 >= m->count)
            m->unused_cursor11 = 0;
        uint32_t id = m->unused_cursor11++;
        Resource *r = &m->objects[id];
        if (r->key.kind != SAMPLED_TEXTURE || g->frames - r->acquired_frame11 < IDLE_FRAMES11 ||
            !unused_image11(g, id))
            continue;
        int rc = park_image11(g, r, NULL);
        if (rc != VK_SUCCESS && rc != VK_ERROR_OUT_OF_HOST_MEMORY && rc != VK_ERROR_OUT_OF_DEVICE_MEMORY)
            g->tiles.error = rc;
        return;
    }
}

static int release_simple_images11(Gpu *g, size_t goal, uint32_t keep) {
    struct Material *m = g->material;
    for (uint32_t i = 0; i < m->count && m->bytes > goal; ++i) {
        if (i == keep || (!unused_image11(g, i) && !idle_clear11(g, i)))
            continue;
        int rc = park_image11(g, &m->objects[i], NULL);
        if (rc == VK_ERROR_OUT_OF_HOST_MEMORY || rc == VK_ERROR_OUT_OF_DEVICE_MEMORY)
            break;
        if (rc != VK_SUCCESS)
            return rc;
    }
    return VK_SUCCESS;
}

static int relieve_images11(Gpu *g, size_t deficit, uint32_t keep) {
    struct Material *m = g->material;
    size_t before = m->bytes;
    size_t goal = deficit < before ? before - deficit : 0;
    CHECK(release_simple_images11(g, goal, keep));
    if (m->bytes <= goal)
        return VK_SUCCESS;
    goal = goal > (64u << 20) ? goal - (64u << 20) : 0;
    Spill11 s = {0};
    int rc = VK_SUCCESS, tried_growth = 0;
    int64_t start_ns = ledger_on() ? gpu_clock_ns() : 0;
    while (m->bytes > goal) {
        Resource *r = NULL;
        for (uint32_t i = 0; i < m->count; ++i) {
            Resource *x = &m->objects[i];
            if (i != keep && (!r || x->referenced < r->referenced ||
                 (x->referenced == r->referenced && x->bytes > r->bytes)) && idle_image11(g, i))
                r = x;
        }
        if (!r)
            break;
        if (!s.pool && (rc = open_spill11(g, &s, r)) != VK_SUCCESS)
            break;
        if (s.buffer.buffer && !tried_growth && before - m->bytes >= (10u << 20) && r->bytes >= (8u << 20)) {
            tried_growth = 1;
            if ((rc = grow_spill11(g, &s)) != VK_SUCCESS)
                break;
        }
        Resource cold;
        uint64_t reads = s.reads, bytes = s.bytes;
        rc = save_image11(g, &s, r, &cold);
        if (start_ns && (s.bytes - bytes >= (8u << 20) || s.reads - reads >= 8))
            fprintf(stderr, "compat snapshot11 fmt=%u w=%u h=%u d=%u levels=%u layers=%u target=%d storage=%u"
                            " reads=%" PRIu64 " bytes=%" PRIu64 " packed=%zu rc=%d\n",
                    r->key.format, r->width, r->height, r->key.depth, r->levels, r->key.layers,
                    !!r->attachment, r->key.storage, s.reads - reads, s.bytes - bytes, cold.bytes, rc);
        if (!rc) {
            evict_image11(g, r, cold);
            continue;
        }
        free_packed11(m, cold.packed11);
        if (rc != VK_INCOMPLETE)
            break;
        r->examined11 = r->changed;
        rc = VK_SUCCESS;
    }
    close_spill11(g, &s);
    if (start_ns && s.pool)
        fprintf(stderr, "compat residency11 saved=%zu total=%" PRIu64 " evicted=%" PRIu64
                        " restored=%" PRIu64 " deficit=%zu rc=%d frame=%" PRIu64
                        " reads=%" PRIu64 " bytes=%" PRIu64 " wait_us=%" PRIu64 " elapsed_us=%" PRId64
                        " host_reads=%" PRIu64 " host_bytes=%" PRIu64 " host_failed=%d\n",
                before - m->bytes, m->evicted_bytes11, m->evictions11, m->restores11, deficit, rc,
                g->frames, s.reads, s.bytes, s.wait_ns / 1000, (gpu_clock_ns() - start_ns) / 1000,
                s.host_reads, s.host_bytes, s.host_failed);
    // Failure to allocate scratch space leaves the usual host recovery available.
    return rc == VK_ERROR_OUT_OF_HOST_MEMORY || rc == VK_ERROR_OUT_OF_DEVICE_MEMORY ? VK_SUCCESS : rc;
}
