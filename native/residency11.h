#pragma once

// Only an actual allocation failure after pool and fence reuse may evict
// images. A separate pool keeps the open batch (and any render pass) intact.
// Copy only completed contents. On failure the original image stays usable.
typedef struct {
    VkCommandPool pool;
    VkCommandBuffer cmd;
    VkFence fence;
    HostBuffer buffer;
    uint64_t reads, bytes, wait_ns;
} Spill11;

static int open_spill11(Gpu *g, Spill11 *s) {
    VkCommandPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .queueFamilyIndex = g->adapter->family, .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT};
    CHECK(vkCreateCommandPool(g->device, &info, NULL, &s->pool));
    CHECK(pool_buffer12(g->device, s->pool, VK_COMMAND_BUFFER_LEVEL_PRIMARY, &s->cmd));
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    CHECK(vkCreateFence(g->device, &fence, NULL, &s->fence));
    return host_buffer(g, &s->buffer, 2u << 20, VK_BUFFER_USAGE_TRANSFER_DST_BIT);
}

static int read_band11(Gpu *g, const Resource *r, Spill11 *s, const VkBufferImageCopy *region) {
    VkCommandBufferBeginInfo start = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                      .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    CHECK(vkResetCommandPool(g->device, s->pool, 0));
    CHECK(vkResetFences(g->device, 1, &s->fence));
    CHECK(vkBeginCommandBuffer(s->cmd, &start));
    VkImageMemoryBarrier turn = copy_transition(r, region->imageSubresource.baseArrayLayer, 1,
                                                region->imageSubresource.mipLevel, 1, 0, 0);
    turn.srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT | VK_ACCESS_MEMORY_READ_BIT;
    vkCmdPipelineBarrier(s->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         0, 0, NULL, 0, NULL, 1, &turn);
    vkCmdCopyImageToBuffer(s->cmd, r->image, turn.newLayout, s->buffer.buffer, 1, region);
    turn.oldLayout = turn.newLayout;
    turn.newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    turn.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    turn.dstAccessMask = VK_ACCESS_SHADER_READ_BIT;
    VkMemoryBarrier host = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT, .dstAccessMask = VK_ACCESS_HOST_READ_BIT};
    vkCmdPipelineBarrier(s->cmd, VK_PIPELINE_STAGE_TRANSFER_BIT,
                         g->adapter->shader_stages | VK_PIPELINE_STAGE_HOST_BIT,
                         0, 1, &host, 0, NULL, 1, &turn);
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

// Preserve exactly the written subresources. For volumes copy as many
// complete Z slices as fit, or one part of a single slice if necessary.
static int pack_level11(Gpu *g, const Resource *r, Spill11 *s, uint32_t layer, uint32_t level,
                        uint8_t **dst, uint8_t *end) {
    uint32_t w = mip_size(r->width, level), h = mip_size(r->height, level);
    uint32_t d = mip_size(r->key.depth, level), dim = sample_formats[r->key.format].block.dim;
    size_t row = (size_t)blocks(w, dim) * r->block_bytes, plane = row * blocks(h, dim);
    if (plane * d > (64u << 20) || row > s->buffer.size)
        return VK_INCOMPLETE; // The regular upload path must be able to restore this level.
    uint32_t step = (uint32_t)(s->buffer.size / row) * dim;
    uint32_t slices = plane > s->buffer.size ? 1 : (uint32_t)(s->buffer.size / plane);
    for (uint32_t z = 0; z < d; z += slices) {
        uint32_t depth = d - z < slices ? d - z : slices;
        for (uint32_t y = 0; y < h; y += step) {
            uint32_t height = h - y < step ? h - y : step;
            VkBufferImageCopy part = {
                .imageSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, level, layer, 1},
                .imageOffset = {0, (int32_t)y, (int32_t)z}, .imageExtent = {w, height, depth}};
            CHECK(read_band11(g, r, s, &part));
            size_t bytes = row * blocks(height, dim) * depth;
            s->bytes += bytes;
            if (!pack_content11(dst, end, s->buffer.mapped, bytes, r->block_bytes, 1))
                return VK_INCOMPLETE;
        }
    }
    return VK_SUCCESS;
}

static int save_image11(Gpu *g, Spill11 *s, const Resource *r, Resource *cold) {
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
    m->evicted_bytes11 += r->bytes - cold.bytes;
    ++m->evictions11;
    destroy_resource(g, r);
    *r = cold;
    m->bytes += cold.bytes;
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

// On an allocation miss, look only at a bounded set of recent clears.
// The old views and image are destroyed before the new bind at offset zero.
static int reuse_clear11(Gpu *g, VkDeviceSize size, uint32_t type, VkDeviceMemory *out) {
    struct Material *m = g->material;
    for (unsigned i = 0; i < sizeof(m->clear_candidates11) / sizeof(uint32_t); ++i) {
        uint32_t id = m->clear_candidates11[i] - 1;
        if (id >= m->count)
            continue;
        Resource *r = &m->objects[id];
        if (r->reusable11 != size || r->memory_type11 != type || !idle_clear11(g, id))
            continue;
        int rc = park_image11(g, r, out);
        return rc == VK_ERROR_OUT_OF_HOST_MEMORY || rc == VK_ERROR_OUT_OF_DEVICE_MEMORY ? VK_SUCCESS : rc;
    }
    return VK_SUCCESS;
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
    int rc = VK_SUCCESS;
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
        if (!s.pool && (rc = open_spill11(g, &s)) != VK_SUCCESS)
            break;
        Resource cold;
        rc = save_image11(g, &s, r, &cold);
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
    if (s.fence) {
        await_fence12(g->driver12, s.fence);
        vkDestroyFence(g->device, s.fence, NULL);
    }
    if (s.pool)
        vkDestroyCommandPool(g->device, s.pool, NULL);
    if (s.buffer.buffer)
        free_host_buffer(g, &s.buffer);
    if (start_ns && s.pool)
        fprintf(stderr, "compat residency11 saved=%zu total=%" PRIu64 " evicted=%" PRIu64
                        " restored=%" PRIu64 " deficit=%zu rc=%d frame=%" PRIu64
                        " reads=%" PRIu64 " bytes=%" PRIu64 " wait_us=%" PRIu64 " elapsed_us=%" PRId64 "\n",
                before - m->bytes, m->evicted_bytes11, m->evictions11, m->restores11, deficit, rc,
                g->frames, s.reads, s.bytes, s.wait_ns / 1000, (gpu_clock_ns() - start_ns) / 1000);
    // Failure to allocate scratch space leaves the usual host recovery available.
    return rc == VK_ERROR_OUT_OF_HOST_MEMORY || rc == VK_ERROR_OUT_OF_DEVICE_MEMORY ? VK_SUCCESS : rc;
}
