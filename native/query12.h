#pragma once

typedef struct Query12 {
    struct Query12 *next;
    VkQueryPool pool;
    uint64_t batch;
    uint64_t writing; // The batch in which one ended last, 0 once its count is there.
    uint32_t count, timestamps;
    uint8_t written[];
} Query12;

int black_query_pool12(Gpu *g, uint32_t type, uint32_t count, Query12 **out) {
    if (!g || !g->device || !(g->adapter->queue_flags & VK_QUEUE_GRAPHICS_BIT) ||
        type > 1 || (type == 1 && !g->tick_hz))
        return VK_ERROR_FEATURE_NOT_PRESENT;
    if (!count || count > (1u << 20))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!out)
        return VK_SUCCESS;
    Query12 *q = calloc(1, sizeof(*q) + count);
    if (!q)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    q->count = count;
    q->timestamps = type == 1;
    VkQueryPoolCreateInfo info = {
        .sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
        .queryType = type == 0 ? VK_QUERY_TYPE_OCCLUSION : VK_QUERY_TYPE_TIMESTAMP,
        .queryCount = count};
    int rc = vkCreateQueryPool(g->device, &info, NULL, &q->pool);
    if (rc != VK_SUCCESS) {
        free(q);
        return rc;
    }
    *out = q;
    return VK_SUCCESS;
}

static void destroy_query12(Gpu *g, Query12 *q) {
    vkDestroyQueryPool(g->device, q->pool, NULL);
    free(q);
}

static void collect_queries12(Gpu *g) {
    while (g->retired_queries12) {
        Query12 *q = g->retired_queries12;
        g->retired_queries12 = q->next;
        destroy_query12(g, q);
    }
}

void black_query_release12(Gpu *g, Query12 *q) {
    if (in_flight(g, q->batch)) {
        q->next = g->retired_queries12;
        g->retired_queries12 = q;
    } else {
        destroy_query12(g, q);
    }
}

int black_query_begin12(Gpu *g, Query12 *q, uint32_t index, int precise) {
    if (!g || !q || q->timestamps || index >= q->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (precise && !g->precise_occlusion12)
        return VK_ERROR_FEATURE_NOT_PRESENT;
    CHECK(begin(g));
    end_draw(g);
    flush_tiles(g);
    vkCmdResetQueryPool(g->cmd, q->pool, index, 1);
    vkCmdBeginQuery(g->cmd, q->pool, index, precise ? VK_QUERY_CONTROL_PRECISE_BIT : 0);
    ++g->counting12;
    ++g->draw_epoch;
    q->written[index] = 0;
    q->batch = g->batch;
    return VK_SUCCESS;
}

int black_query_end12(Gpu *g, Query12 *q, uint32_t index) {
    if (!g || !q || index >= q->count)
        return VK_ERROR_INITIALIZATION_FAILED;
    CHECK(begin(g));
    end_draw(g);
    if (q->timestamps) {
        vkCmdResetQueryPool(g->cmd, q->pool, index, 1);
        vkCmdWriteTimestamp(g->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, q->pool, index);
    } else {
        vkCmdEndQuery(g->cmd, q->pool, index);
        --g->counting12;
    }
    q->writing = g->batch;
    q->written[index] = 1;
    q->batch = g->batch;
    return VK_SUCCESS;
}

int black_gpu_submit12(Gpu *g, int target);
int black_gpu_complete(Gpu *g, int wait);

int black_query_read12(Gpu *g, Query12 *q, uint32_t first, uint32_t count, uint64_t *values) {
    if (!g || !q || !values || !count || first >= q->count || count > q->count - first ||
        memchr(q->written + first, 0, count))
        return VK_ERROR_INITIALIZATION_FAILED;
    if (g->recording && q->batch == g->batch) {
        CHECK(black_gpu_submit12(g, 0));
        CHECK(black_gpu_complete(g, 1));
    }
    // Until the reset is with the driver, the last counts still look valid.
    settle_driver12(g->driver12, DRAIN_QUERY12);
    CHECK(driver_error12(g->driver12));
    return vkGetQueryPoolResults(g->device, q->pool, first, count, count * 8, values, 8,
                                 VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
}

// Adreno's driver sees no work in a query that has just ended, so no barrier
// makes the copy of its count wait, and the program gets a zero. After a command
// that writes memory it does wait. The copy comes next and takes the same place.
static int settle_counts12(Gpu *g, Query12 *q, Heap12 *dst, uint64_t offset, uint32_t count) {
    if (!g->tiles.adreno || q->timestamps || q->writing != g->batch)
        return 0;
    q->writing = 0;
    const VkMemoryBarrier all = {.sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER, .srcAccessMask = VK_ACCESS_MEMORY_WRITE_BIT,
                                 .dstAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, NULL,
                         0, NULL);
    vkCmdFillBuffer(g->cmd, dst->storage.buffer, offset, count * 8ull, 0);
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 1, &all, 0, NULL,
                         0, NULL);
    return 1;
}

// Resolve to the same ordered scratch used for ExecuteIndirect. Unlike a
// READBACK heap, this buffer is writable from a compute shader. Keep the
// two spare words before the counts so every query stays aligned to 8.
static void binary_counts12(Gpu *g, Query12 *q, uint32_t first, uint32_t count, Heap12 *dst, uint64_t offset) {
    Heap12 *scratch = g->indirect12->scratch;
    VkBuffer buffer = scratch->storage.buffer;
    const uint8_t *written = q->written + first;
    access12(g, scratch, VK_ACCESS_TRANSFER_WRITE_BIT);
    // The Adreno workaround already clears the whole window. Elsewhere,
    // clear only if there are gaps, before the copies overwrite their rows.
    if (!settle_counts12(g, q, scratch, 8, count) && memchr(written, 0, count)) {
        vkCmdFillBuffer(g->cmd, buffer, 8, 8ull * count, 0);
        access12(g, scratch, VK_ACCESS_TRANSFER_WRITE_BIT);
    }
    // WAIT is safe only on a written run. Normalize all runs together.
    for (uint32_t i = 0; i < count;) {
        uint32_t start = i;
        while (i < count && written[i])
            ++i;
        vkCmdCopyQueryPoolResults(g->cmd, q->pool, first + start, i - start, buffer, 8 + 8ull * start, 8,
                                  VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
        while (i < count && !written[i])
            ++i;
    }
    q->batch = g->batch;
    access12(g, scratch, UAV_ACCESS12);
    dispatch_scratch12(g, (IndirectLimits12){.rows = count, .words = 2, .stride_words = 2});
    access12(g, scratch, VK_ACCESS_TRANSFER_READ_BIT);
    access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT);
    VkBufferCopy copy = {8, offset, 8ull * count};
    vkCmdCopyBuffer(g->cmd, buffer, dst->storage.buffer, 1, &copy);
}

// A run of slots that were all written, or all skipped.
static int resolve_run12(Gpu *g, Query12 *q, uint32_t first, uint32_t count,
                         int binary, Heap12 *dst, uint64_t offset) {
    if (!q->written[first]) {
        CHECK(begin(g));
        end_draw(g);
        access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT);
        vkCmdFillBuffer(g->cmd, dst->storage.buffer, offset, 8ull * count, 0);
        return VK_SUCCESS;
    }
    // An imprecise Vulkan query may return any non-zero value for visible samples.
    // D3D12 requires exactly one. Normalize only the binary path.
    if (binary) {
        uint64_t values[256];
        for (uint32_t i = 0; i < count; i += 256) {
            uint32_t n = count - i < 256 ? count - i : 256;
            CHECK(black_query_read12(g, q, first + i, n, values));
            for (uint32_t j = 0; j < n; ++j)
                values[j] = !!values[j];
            CHECK(black_heap_immediate12(g, dst, offset + 8 * i, values, n * 8, 0));
        }
        return VK_SUCCESS;
    }
    CHECK(begin(g));
    end_draw(g);
    access12(g, dst, VK_ACCESS_TRANSFER_WRITE_BIT);
    settle_counts12(g, q, dst, offset, count);
    vkCmdCopyQueryPoolResults(g->cmd, q->pool, first, count, dst->storage.buffer,
                              offset, 8, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
    q->batch = g->batch;
    return VK_SUCCESS;
}

int black_query_resolve12(Gpu *g, Query12 *q, uint32_t first, uint32_t count,
                          int binary, Heap12 *dst, uint64_t offset) {
    if (!g || !q || !count || first >= q->count || count > q->count - first ||
        !dst || dst->retired || dst->kind == UPLOAD12 || offset % 8 ||
        offset > dst->storage.size || count > (dst->storage.size - offset) / 8)
        return VK_ERROR_INITIALIZATION_FAILED;
    if (!memchr(q->written + first, 1, count))
        return resolve_run12(g, q, first, count, binary, dst, offset);
#ifdef __APPLE__
    // MoltenVK can return stale counter samples for a copy in the writing submission.
    if (g->recording && q->writing == g->batch) {
        CHECK(black_gpu_submit12(g, 0));
        CHECK(black_gpu_complete(g, 1));
    }
#endif
    int gpu = binary && !g->indirect.args && (g->adapter->queue_flags & VK_QUEUE_COMPUTE_BIT);
    if (gpu) {
        int rc = ensure_indirect12(g);
        if (rc == VK_ERROR_DEVICE_LOST)
            return rc;
        gpu = rc == VK_SUCCESS;
    }
    for (uint32_t i = 0; i < count;) {
        const uint8_t *written = q->written + first + i;
        uint32_t n = count - i;
        if (gpu && *written) {
            // Skip large empty tails without dispatching over them.
            if (n > 65536)
                n = 65536;
            while (!written[n - 1])
                --n;
            CHECK(begin(g));
            end_draw(g);
            binary_counts12(g, q, first + i, n, dst, offset + 8ull * i);
        } else {
            const uint8_t *next = memchr(written, !*written, n);
            if (next)
                n = (uint32_t)(next - written);
            CHECK(resolve_run12(g, q, first + i, n, binary, dst, offset + 8ull * i));
        }
        i += n;
    }
    return VK_SUCCESS;
}

// The GPU time now, in the ticks that timestamp queries write.
int32_t black_gpu_now12(const Gpu *g, uint64_t *ticks) {
    if (!g->calibrate12)
        return VK_ERROR_EXTENSION_NOT_PRESENT;
    const VkCalibratedTimestampInfoEXT clock = {
        .sType = VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_EXT,
        .timeDomain = VK_TIME_DOMAIN_DEVICE_EXT};
    uint64_t deviation;
    return g->calibrate12(g->device, 1, &clock, ticks, &deviation);
}
