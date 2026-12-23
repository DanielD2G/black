#pragma once

typedef struct Query12 {
    struct Query12 *next;
    VkQueryPool pool;
    uint64_t batch;
#ifdef __APPLE__
    uint64_t writing;
#endif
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
    }
#ifdef __APPLE__
    q->writing = g->batch;
#endif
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
    return vkGetQueryPoolResults(g->device, q->pool, first, count, count * 8, values, 8,
                                 VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
}

int black_query_resolve12(Gpu *g, Query12 *q, uint32_t first, uint32_t count,
                          int binary, Heap12 *dst, uint64_t offset) {
    if (!g || !q || !count || first >= q->count || count > q->count - first ||
        !dst || dst->retired || dst->kind == UPLOAD12 || offset % 8 ||
        offset > dst->storage.size || count > (dst->storage.size - offset) / 8)
        return VK_ERROR_INITIALIZATION_FAILED;
    // WAIT is safe only after each slot has an earlier write on this queue.
    if (memchr(q->written + first, 0, count))
        return VK_NOT_READY;
#ifdef __APPLE__
    // MoltenVK can return stale counter samples for a copy in the writing submission.
    if (g->recording && q->writing == g->batch) {
        CHECK(black_gpu_submit12(g, 0));
        CHECK(black_gpu_complete(g, 1));
    }
#endif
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
    vkCmdCopyQueryPoolResults(g->cmd, q->pool, first, count, dst->storage.buffer,
                              offset, 8, VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT);
    q->batch = g->batch;
    return VK_SUCCESS;
}
