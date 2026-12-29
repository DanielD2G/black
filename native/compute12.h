#pragma once

static void compute_images12(Gpu *g, const DescriptorLayout *layout, const Bound12 *items) {
    VkImageMemoryBarrier clear[8], ready[MAX_BINDINGS];
    VkPipelineStageFlags src = 0, dst = VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
    uint32_t clears = 0, count = 0, repeat_write = 0;
    for (uint32_t i = 0; i < layout->slots; ++i) {
        VkDescriptorType type = layout->bindings[i].descriptorType;
        if (type != VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE && type != VK_DESCRIPTOR_TYPE_STORAGE_IMAGE)
            continue;
        Surface12 *s = items[i].surface;
        Target *target = &s->target;
        flush_tile_target(g, target);
        s->batch = g->batch;
        VkImageLayout next = VK_IMAGE_LAYOUT_GENERAL;
        if (type == VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE) {
            if (s->format == VK_FORMAT_D32_SFLOAT) {
                sample_depth12(g, s);
                continue;
            }
            next = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
            if (target->layout == next)
                continue;
            dst |= g->adapter->shader_stages;
        } else if (target->layout == VK_IMAGE_LAYOUT_GENERAL) {
            src |= VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
            // A single memory barrier covers all repeated UAV accesses without a layout change.
            repeat_write = 1;
            continue;
        } else if (target->layout == VK_IMAGE_LAYOUT_UNDEFINED) {
            // A first dispatch may write only part of a newly allocated surface.
            clear[clears++] = image_transition(target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
            target->layout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        }
        src |= image_stage(g, target->layout);
        ready[count++] = image_transition(target, next);
        target->layout = next;
        move_image12(g, s);
    }
    if (clears) {
        VkClearColorValue zero = {0};
        vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0, 0, NULL, 0, NULL, clears, clear);
        for (uint32_t i = 0; i < clears; ++i) {
            VkImageSubresourceRange range = rgba;
            range.baseArrayLayer = clear[i].subresourceRange.baseArrayLayer;
            vkCmdClearColorImage(g->cmd, clear[i].image, clear[i].newLayout, &zero, 1, &range);
        }
    }
    if (!count && !repeat_write)
        return;
    VkMemoryBarrier write = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                              .srcAccessMask = VK_ACCESS_SHADER_WRITE_BIT,
                              .dstAccessMask = VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT};
    vkCmdPipelineBarrier(g->cmd, src, dst, 0, repeat_write, &write, 0, NULL, count, ready);
}

#ifdef BLACK_SSBO_DXIL
int black_gpu_storage_limits12(Gpu *g, uint64_t *alignment, uint64_t *bytes, uint32_t *slots) {
    if (!g || !g->adapter || !alignment || !bytes || !slots)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!(g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    const VkPhysicalDeviceLimits *limits = &g->adapter->limits;
    *alignment = limits->minStorageBufferOffsetAlignment;
    *bytes = limits->maxStorageBufferRange;
    *slots = limits->maxPerStageDescriptorStorageBuffers;
    if (*slots > limits->maxDescriptorSetStorageBuffers)
        *slots = limits->maxDescriptorSetStorageBuffers;
    if (*slots > limits->maxPerStageResources)
        *slots = limits->maxPerStageResources;
    return VK_SUCCESS;
}

static int buffer_set12(Gpu *g, DescriptorLayout *layout, const VkDescriptorBufferInfo *views,
                        Descriptors **out) {
    uint32_t count = layout->slots;
    size_t bytes = count * sizeof(*views);
    Descriptors *entry = NULL;
    VkDescriptorBufferInfo *saved = NULL;
    unsigned pools = 0;
    // Heap handles stay live for this batch only. Never compare or bind stale handles after a fence.
    for (Pool *pool = layout->pools; pool; pool = pool->next) {
        ++pools;
        for (uint32_t i = 0; i < pool->used; ++i) {
            Descriptors *candidate = &pool->entries[i];
            VkDescriptorBufferInfo *key = &pool->buffers12[i * count];
            if (candidate->batch == g->batch) {
                if (!memcmp(key, views, bytes)) {
                    *out = candidate;
                    return VK_SUCCESS;
                }
            } else if (!entry && !in_flight(g, candidate->batch)) {
                entry = candidate;
                saved = key;
            }
        }
    }
    if (!entry) {
        CHECK(allocate_descriptor(g, layout, pools, &entry));
        saved = &layout->pools->buffers12[(layout->pools->used - 1) * count];
    }
    VkWriteDescriptorSet writes[MAX_BINDINGS];
    for (uint32_t i = 0; i < count; ++i)
        writes[i] = (VkWriteDescriptorSet){.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            .dstSet = entry->set, .dstBinding = layout->bindings[i].binding, .descriptorCount = 1,
            .descriptorType = layout->bindings[i].descriptorType, .pBufferInfo = &views[i]};
    vkUpdateDescriptorSets(g->device, count, writes, 0, NULL);
    memcpy(saved, views, bytes);
    *out = entry;
    return VK_SUCCESS;
}

static int compute_buffers12(Gpu *g, uint32_t program, const uint32_t *words, size_t size_bytes,
                             const Binding *bindings, uint32_t count, const Bound12 *items,
                             uint32_t x, uint32_t y, uint32_t z) {
    uint64_t alignment, max_bytes;
    uint32_t slots;
    CHECK(black_gpu_storage_limits12(g, &alignment, &max_bytes, &slots));
    VkDescriptorBufferInfo views[MAX_BINDINGS] = {0};
    Heap12 *heaps[16];
    VkAccessFlags access[16] = {0};
    uint64_t seen[3] = {0};
    uint32_t structured = 0, counters = 0, used = 0, heap_count = 0, view_count = 0, uavs = 0;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t n = bindings[i].number, stride = bindings[i].vectors;
        uint64_t bit = UINT64_C(1) << (n % 64);
        if (n >= 176 || (seen[n / 64] & bit))
            return VK_ERROR_INITIALIZATION_FAILED;
        seen[n / 64] |= bit;
        if (n >= 128 && n < 160) {
            if (n < 144 || n >= 158 || bindings[i].layers || !stride || stride > 4096 ||
                !items[i].data || items[i].bytes != 16 * stride)
                return VK_ERROR_INITIALIZATION_FAILED;
            continue;
        }
        if (n < 168)
            ++view_count;
        if (bindings[i].layers != UINT32_MAX - 3 || stride > 512 || used == slots ||
            used == 16 || view_count > 8)
            return VK_ERROR_FEATURE_NOT_PRESENT;
        Heap12 *heap = items[i].heap;
        uint64_t offset = items[i].sampler[0] | ((uint64_t)items[i].sampler[1] << 32);
        uint32_t bytes = items[i].bytes;
        if (!heap || heap->owner != g || heap->retired || heap->kind != DEFAULT12 ||
            !bytes || bytes > max_bytes || offset % alignment || offset % 4 ||
            offset > heap->storage.size || bytes > heap->storage.size - offset ||
            bytes % (stride ? 4 * stride : 4) ||
            memcmp(items[i].sampler + 2, (uint32_t[11]){0}, 11 * sizeof(uint32_t)))
            return VK_ERROR_INITIALIZATION_FAILED;
        if (n >= 168) {
            if (stride || bytes != 4 || offset % 4096)
                return VK_ERROR_INITIALIZATION_FAILED;
            counters |= 1u << (n - 168);
        } else if (n >= 160) {
            ++uavs;
            if (stride)
                structured |= 1u << (n - 160);
        }
        for (uint32_t j = 0; j < i; ++j)
            if ((n >= 160 || bindings[j].number >= 160) &&
                views[j].buffer == heap->storage.buffer && offset < views[j].offset + views[j].range &&
                views[j].offset < offset + bytes)
                return VK_ERROR_INITIALIZATION_FAILED;
        views[i] = (VkDescriptorBufferInfo){heap->storage.buffer, offset, bytes};
        ++used;
        uint32_t j = 0;
        while (j < heap_count && heaps[j] != heap)
            ++j;
        if (j == heap_count)
            heaps[heap_count++] = heap;
        access[j] |= n < 128 ? VK_ACCESS_SHADER_READ_BIT : UAV_ACCESS12;
    }
    if (!uavs || (counters & ~structured))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!x || !y || !z)
        return VK_SUCCESS;
    ComputeProgram *item;
    CHECK(compute_pipeline(g, program, words, size_bytes, bindings, count, DISPATCH_BUFFERS12, &item));
    DescriptorLayout *layout = item->layout;
    for (uint32_t i = 0; i < count; ++i)
        if (layout->bindings[i].binding != bindings[i].number || layout->layers[i] != bindings[i].layers ||
            layout->vectors[i] != bindings[i].vectors)
            return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    uint32_t offsets[MAX_BINDINGS];
    for (uint32_t i = 0; i < count; ++i) {
        if (layout->bindings[i].descriptorType != VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC)
            continue;
        uint32_t id;
        CHECK(uniform12(g, i, items[i].data, items[i].bytes, 0, &id, &offsets[layout->dynamic_index[i]]));
        views[i] = (VkDescriptorBufferInfo){g->material->objects[id].uniform.buffer, 0, items[i].bytes};
    }
    Descriptors *entry;
    CHECK(buffer_set12(g, layout, views, &entry));
    end_draw(g);
    g->colors12.count = 0;
    g->draw_surface = NULL;
    g->draw_depth12 = NULL;
    for (uint32_t i = 0; i < heap_count; ++i)
        access12(g, heaps[i], access[i]);
    dispatch_compute(g, item, entry, offsets, x, y, z);
    return VK_SUCCESS;
}
#endif

int black_gpu_compute12(Gpu *g, uint32_t program, const uint32_t *words, size_t size_bytes,
                        const Binding *bindings, uint32_t count, const Bound12 *items,
                        uint32_t x, uint32_t y, uint32_t z) {
    if (!g || !program || !bindings || !count || count > MAX_BINDINGS || !items)
        return VK_ERROR_INITIALIZATION_FAILED;
    const uint32_t *max = g->adapter->limits.maxComputeWorkGroupCount;
    if (!(g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT) ||
        x > max[0] || y > max[1] || z > max[2])
        return VK_ERROR_FEATURE_NOT_PRESENT;
    LayoutKind kind = DISPATCH12;
    Heap12 *heap = NULL;
    VkDescriptorBufferInfo output;
    for (uint32_t i = 0; i < count; ++i) {
        if (bindings[i].number < 160)
            continue;
#ifdef BLACK_SSBO_DXIL
        int scatter = bindings[i].layers == SCATTER12;
        if (bindings[i].layers == FLOAT_BUFFER12 || scatter) {
            uint32_t stride = bindings[i].vectors;
            int volume = !scatter && stride == 2;
            if (volume) {
                if (count != 2 || i != 1 || x != 1 || bindings[0].number != 0 ||
                    bindings[0].vectors || bindings[0].layers != UINT32_MAX - 1 ||
                    items[0].format != 16 || bindings[i].number != 160)
                    return VK_ERROR_INITIALIZATION_FAILED;
            } else {
                if (count != (scatter ? 6u : 5u) || bindings[i].number != 160 || z != 1 ||
                    (scatter ? (y != 1 || !stride || stride > 512) : stride != 1))
                    return VK_ERROR_INITIALIZATION_FAILED;
                uint32_t seen = 0, resources = 0;
                for (uint32_t j = 0; j < count; ++j) {
                    Binding b = bindings[j];
                    if (j == i)
                        continue;
                    if (!b.number || (scatter && b.number == 2)) {
                        resources |= 1u << b.number;
                        if (!b.vectors && b.layers == 1)
                            seen |= 1;
                        if (scatter && b.layers == UINT32_MAX - 3 && b.vectors && b.vectors <= 512 &&
                            items[j].bytes && items[j].bytes % (4 * b.vectors) == 0)
                            seen |= 16;
                    }
                    if (b.number == 1 && !b.vectors && b.layers == UINT32_MAX - 3)
                        seen |= 2;
                    if (b.number == 128 && !b.vectors && !b.layers)
                        seen |= 4;
                    if (b.number == 144 && b.vectors == 1 && !b.layers)
                        seen |= 8;
                }
                if (seen != (scatter ? 31u : 15u) || resources != (scatter ? 5u : 1u))
                    return VK_ERROR_INITIALIZATION_FAILED;
            }
            uint64_t alignment, max_bytes;
            uint32_t slots;
            CHECK(black_gpu_storage_limits12(g, &alignment, &max_bytes, &slots));
            heap = items[i].heap;
            uint64_t offset = items[i].sampler[0] | ((uint64_t)items[i].sampler[1] << 32);
            uint32_t bytes = items[i].bytes;
            if (!heap || heap->owner != g || heap->retired || heap->kind != DEFAULT12 ||
                slots < (scatter ? 3u : 2u) || !bytes || bytes > max_bytes || offset % alignment || offset % 4 ||
                offset > heap->storage.size || bytes > heap->storage.size - offset || bytes % (4 * stride) ||
                memcmp(items[i].sampler + 2, (uint32_t[11]){0}, 11 * sizeof(uint32_t)))
                return VK_ERROR_INITIALIZATION_FAILED;
            output = (VkDescriptorBufferInfo){heap->storage.buffer, offset, bytes};
            kind = DISPATCH_LINEAR12;
            break;
        }
        if (bindings[i].layers == UINT32_MAX - 3)
            return compute_buffers12(g, program, words, size_bytes, bindings, count, items, x, y, z);
#endif
        static const uint32_t formats[] = {28, 41, 16};
        if (bindings[i].vectors >= sizeof(formats) / sizeof(*formats) ||
            items[i].format != formats[bindings[i].vectors])
            return VK_ERROR_FORMAT_NOT_SUPPORTED;
        if (!bindings[i].vectors && !g->adapter->storage_rgba8)
            return VK_ERROR_FEATURE_NOT_PRESENT;
    }
    if (!x || !y || !z)
        return VK_SUCCESS;
    ComputeProgram *item;
    CHECK(compute_pipeline(g, program, words, size_bytes, bindings, count, kind, &item));
    if (heap)
        for (uint32_t i = 0; i < count; ++i)
            if (item->layout->bindings[i].binding != bindings[i].number ||
                item->layout->layers[i] != bindings[i].layers || item->layout->vectors[i] != bindings[i].vectors)
                return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    g->colors12.count = 0;
    g->draw_surface = NULL;
    g->draw_depth12 = NULL;
    uint32_t offsets[MAX_BINDINGS];
    Descriptors *entry;
    CHECK(descriptors12(g, item->layout, items, offsets, heap ? &output : NULL, &entry));
    if (heap)
        access12(g, heap, UAV_ACCESS12);
    compute_images12(g, item->layout, items);
    dispatch_compute(g, item, entry, offsets, x, y, z);
    return VK_SUCCESS;
}

int black_gpu_clear_uav12(Gpu *g, Surface12 *s, const float *color, uint32_t mip) {
    if (!g || !s || !color || !(s->usage & VK_IMAGE_USAGE_STORAGE_BIT) ||
        !(s->usage & VK_IMAGE_USAGE_TRANSFER_DST_BIT) || s->layers != 1 || mip >= s->target.levels)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    CHECK(prepare_image(g, &s->target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL));
    VkClearColorValue value;
    memcpy(value.float32, color, sizeof(value.float32));
    clear_level12(g, s, mip, &value);
    s->missing_mips &= ~(1u << mip);
    s->batch = g->batch;
    return VK_SUCCESS;
}

// Clears one mip of some layers, or only some rectangles of it.
int black_clear_layers12(Gpu *g, Surface12 *s, const float *color, uint32_t mip, uint32_t first, uint32_t n,
                         const uint32_t *rects, uint32_t count) {
    if (!g || !s || !color || !(s->usage & VK_IMAGE_USAGE_STORAGE_BIT) || s->type != VK_IMAGE_TYPE_2D ||
        mip >= s->target.levels || first >= s->layers || n > s->layers - first)
        return VK_ERROR_FORMAT_NOT_SUPPORTED;
    VkClearColorValue value;
    memcpy(value.float32, color, sizeof(value.float32));
    Surface12 *flat = NULL;
    if (count) {
        // Vulkan clears whole subresources, so the rectangles come from another image.
        uint32_t w = 1, h = 1;
        for (uint32_t i = 0; i < count; ++i) {
            const uint32_t *r = rects + 4 * i;
            w = w > r[2] - r[0] ? w : r[2] - r[0];
            h = h > r[3] - r[1] ? h : r[3] - r[1];
        }
        CHECK(black_surface_create12(g, w, h, s->format12, 0, &flat));
        int rc = prepare_image(g, &flat->target, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL);
        if (!rc) {
            clear_level12(g, flat, 0, &value);
            flat->batch = g->batch;
            rc = prepare_image(g, &flat->target, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL);
        }
        if (rc) {
            black_surface_release12(g, flat);
            return rc;
        }
    }
    int rc = VK_SUCCESS;
    const VkExtent3D size = {mip_size(s->extent.width, mip), mip_size(s->extent.height, mip), 1};
    for (uint32_t layer = first; !rc && layer < first + n; ++layer) {
        if (count && undefined_part12(s, mip, layer))
            rc = initialize_mips12(g, s, 1u << mip, layer);
        if (!rc)
            rc = prepare_transfer12(g, s, layer, mip, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0);
        const uint32_t slice = layer + s->target.slice;
        if (!rc && !count)
            clear_image(g, s->target.image, s->format, several_formats12(s), mip, slice, size, &value);
        for (uint32_t i = 0; !rc && i < count; ++i) {
            const uint32_t *r = rects + 4 * i;
            const VkImageCopy copy = {.srcSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1},
                                      .dstSubresource = {VK_IMAGE_ASPECT_COLOR_BIT, mip, slice, 1},
                                      .dstOffset = {(int32_t)r[0], (int32_t)r[1], 0},
                                      .extent = {r[2] - r[0], r[3] - r[1], 1}};
            vkCmdCopyImage(g->cmd, flat->target.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, s->target.image,
                           VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy);
        }
    }
    if (flat)
        black_surface_release12(g, flat);
    if (rc)
        return rc;
    s->missing_mips &= ~(1u << mip);
    s->batch = g->batch;
    return VK_SUCCESS;
}

int black_gpu_global_uav12(Gpu *g) {
    CHECK(begin(g));
    end_draw(g);
    VkPipelineStageFlags stages = VK_PIPELINE_STAGE_TRANSFER_BIT;
    VkAccessFlags writes = VK_ACCESS_TRANSFER_WRITE_BIT;
    if (g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT) {
        stages |= VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT;
        writes |= VK_ACCESS_SHADER_WRITE_BIT;
    }
    VkAccessFlags accesses = writes;
    if (stages & VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT)
        accesses |= VK_ACCESS_SHADER_READ_BIT;
    VkMemoryBarrier barrier = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                               .srcAccessMask = writes, .dstAccessMask = accesses};
    vkCmdPipelineBarrier(g->cmd, stages, stages, 0, 1, &barrier, 0, NULL, 0, NULL);
    return VK_SUCCESS;
}
