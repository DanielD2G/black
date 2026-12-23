// The queue is ordered. Keep the submitted batches alive while their successor
// records. Everything writable by the host belongs to one slot.
typedef struct Deferred12 {
    VkCommandPool pool;
    VkCommandBuffer cmd;
    VkFence ready;
    struct Geometry *geometry;
    Multisample msaa;
    struct Uniforms12 *uniforms;
    struct Raw12 *raw;
    GpuTime *time;
    Splits11 splits;
    // D3D11 keeps one set of buffers. Only what waits for a fence has a pair.
    int eleven, flushed;
    VkCommandBuffer spare;
    VkFence flush_fence;
    struct QueryPage *queries;
    Resource *resources;
    uint32_t resource_count, resource_capacity;
    Variant *variants;
    ComputeProgram *programs;
#ifdef BLACK_DISPLAY
    VkSemaphore imported, exported;
#endif
    // What D3D12 released while the held batch could still read it.
    struct Heap12 *heaps;
    Surface12 *surfaces;
    struct Query12 *released;
    unsigned trace;
    // A thread waits for `ready`, so it may not start over yet.
    int watched;
} Deferred12;

#define ROTATE12(a, b) do { __typeof__(a) temp = (a); (a) = (b); (b) = temp; } while (0)
static void swap_retired11(Gpu *g, Deferred12 *d) {
    ROTATE12(g->queries, d->queries);
    if (g->material) {
        ROTATE12(g->material->retired, d->resources);
        ROTATE12(g->material->retired_count, d->resource_count);
        ROTATE12(g->material->retired_capacity, d->resource_capacity);
    }
    if (g->draw)
        ROTATE12(g->draw->retired, d->variants);
    if (g->compute11)
        ROTATE12(g->compute11->retired, d->programs);
}

// What the finished batch had retired, while the open one keeps its own lists.
static int collect_retired11(Gpu *g, Deferred12 *d) {
    swap_retired11(g, d);
    int rc = g->queries ? collect_queries(g) : VK_SUCCESS;
    if (g->material)
        collect_material(g);
    if (g->draw)
        discard_variants(g, &g->draw->retired);
    if (g->compute11)
        discard_compute11(g, &g->compute11->retired);
    swap_retired11(g, d);
    return rc;
}

static void swap_retired12(Gpu *g, Deferred12 *d) {
    ROTATE12(g->retired_heaps12, d->heaps);
    ROTATE12(g->retired_surfaces12, d->surfaces);
    ROTATE12(g->retired_queries12, d->released);
}

static void collect_retired12(Gpu *g, Deferred12 *d) {
    swap_retired12(g, d);
    collect_heaps12(g, 0);
    collect_surfaces12(g, 0);
    collect_queries12(g);
    swap_retired12(g, d);
}

static void free_slot12(Gpu *g, unsigned i) {
    Deferred12 *d = g->prior12[i];
    if (!d)
        return;
    if (i < g->held12 && d->time)
        gpu_time_complete(d->time);
    gpu_time_free(d->time);
    collect_retired11(g, d);
    collect_retired12(g, d);
    free(d->resources);
    ROTATE12(g->queries, d->queries);
    free_queries(g);
    ROTATE12(g->queries, d->queries);
    vkDestroyFence(g->device, d->flush_fence, NULL);
    struct Geometry *active = g->geometry;
    g->geometry = d->geometry;
    free_geometry(g);
    g->geometry = active;
    free(d->uniforms);
    free(d->raw);
#ifdef BLACK_DISPLAY
    vkDestroySemaphore(g->device, d->imported, NULL);
    vkDestroySemaphore(g->device, d->exported, NULL);
#endif
    if (!d->watched)
        vkDestroyFence(g->device, d->ready, NULL);
    vkDestroyCommandPool(g->device, d->pool, NULL);
    vkDestroyCommandPool(g->device, d->splits.pool, NULL);
    free(d);
    g->prior12[i] = NULL;
}

static void free_defer12(Gpu *g) {
    for (unsigned i = 0; i < HELD12; ++i)
        free_slot12(g, i);
    g->held12 = 0;
    while (g->mark_count12)
        vkDestroyFence(g->device, g->marks12[--g->mark_count12], NULL);
}

static VkFence spare_fence12(Gpu *g) {
    if (g->mark_count12)
        return g->marks12[--g->mark_count12];
    VkFenceCreateInfo info = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkFence fence;
    return vkCreateFence(g->device, &info, NULL, &fence) ? VK_NULL_HANDLE : fence;
}

// A fence behind everything submitted so far. The batches reuse and export
// theirs, so nobody can wait for those while the device goes on.
VkFence black_gpu_mark12(Gpu *g) {
    VkFence fence = spare_fence12(g);
    if (fence && vkQueueSubmit(g->queue, 0, NULL, fence)) {
        vkDestroyFence(g->device, fence, NULL);
        return VK_NULL_HANDLE;
    }
    return fence;
}

// The fence of a held batch, for a thread that waits while the device goes on.
// The batch leaves it behind when it retires. Null if someone has it already.
VkFence black_gpu_watch12(Gpu *g, unsigned at) {
    Deferred12 *d = at < g->held12 ? g->prior12[at] : NULL;
    if (!d || d->eleven || d->watched)
        return VK_NULL_HANDLE;
    d->watched = 1;
    return d->ready;
}

// Takes back a fence that the device has signalled.
void black_gpu_unmark12(Gpu *g, VkFence fence) {
    for (unsigned i = 0; i < g->held12; ++i)
        if (g->prior12[i]->ready == fence) {
            // Its batch still needs it.
            g->prior12[i]->watched = 0;
            return;
        }
    if (g->mark_count12 < MARKS12 && !vkResetFences(g->device, 1, &fence))
        g->marks12[g->mark_count12++] = fence;
    else
        vkDestroyFence(g->device, fence, NULL);
}

static int spare12(Gpu *g, Deferred12 *d) {
    VkCommandPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .queueFamilyIndex = g->adapter->family, .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT};
    CHECK(vkCreateCommandPool(g->device, &pool, NULL, &d->pool));
    VkCommandBufferAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool = d->pool, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1};
    CHECK(vkAllocateCommandBuffers(g->device, &alloc, &d->cmd));
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    CHECK(vkCreateFence(g->device, &fence, NULL, &d->ready));
#ifdef BLACK_DISPLAY
    if (g->imported) {
        VkSemaphoreCreateInfo sem = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
        CHECK(vkCreateSemaphore(g->device, &sem, NULL, &d->imported));
    }
#endif
    if (g->stats.time) {
        d->time = calloc(1, sizeof(*d->time));
        if (!d->time)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        d->time->device = g->device;
        d->time->mask = g->stats.time->mask;
        d->time->period = g->stats.time->period;
    }
    const char *flag = getenv("BLACK_LOAD_STATS");
    d->trace = flag && !strcmp(flag, "1");
    return VK_SUCCESS;
}

// Release the logical ID in every replica. Physical pages are freed or
// overwritten only by subsequent allocations in that slot after its fence.
void black_gpu_release_upload12(Gpu *g, uint32_t id) {
    black_gpu_buffer_release(g, id);
    struct Geometry *active = g->geometry;
    for (unsigned i = 0; i < HELD12; ++i)
        if (g->prior12[i]) {
            g->geometry = g->prior12[i]->geometry;
            black_gpu_buffer_release(g, id);
        }
    g->geometry = active;
}

// Retires the oldest batch, if any waits for its fence.
int black_gpu_prior12(Gpu *g, int wait) {
    if (!g->held12)
        return VK_SUCCESS;
    Deferred12 *d = g->prior12[0];
    VkResult status = vkGetFenceStatus(g->device, d->ready);
    uint64_t elapsed = 0;
    if (status == VK_NOT_READY && wait) {
        uint64_t start = fence_clock();
        status = vkWaitForFences(g->device, 1, &d->ready, VK_TRUE, 5000000000ULL);
        elapsed = fence_clock() - start;
        g->wait_ns += elapsed;
    }
    CHECK(status);
    if (d->watched) {
        VkFence next = spare_fence12(g);
        if (!next)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        d->ready = next;
        d->watched = 0;
    } else {
        CHECK(vkResetFences(g->device, 1, &d->ready));
    }
    if (d->trace)
        fprintf(stderr, "compat retire12 batch=%llu wait_ns=%llu\n",
                (unsigned long long)g->held_batch12[0], (unsigned long long)elapsed);
    if (d->time)
        gpu_time_complete(d->time);
    --g->held12;
    for (unsigned i = 0; i < g->held12; ++i) {
        g->prior12[i] = g->prior12[i + 1];
        g->held_batch12[i] = g->held_batch12[i + 1];
    }
    g->prior12[g->held12] = d;
    if (!d->eleven) {
        collect_retired12(g, d);
        return collect_retired11(g, d);
    }
    d->eleven = 0;
    if (d->flushed)
        CHECK(vkResetFences(g->device, 1, &d->flush_fence));
    d->flushed = 0;
    return collect_retired11(g, d);
}

// How many submitted batches still keep their slot, and whether that is all of them.
unsigned black_gpu_held12(const Gpu *g) { return g->held12; }
int black_gpu_full12(const Gpu *g) { return g->held12 >= g->held_limit12; }

// Whether the open pass can go on in another batch at little cost. One that is
// drawn directly has its images in memory anyway. What a pass drops at its end
// would be lost.
static int divides12(const Gpu *g) {
    return g->rendering == 2 && !g->tiles.discard && !g->tiles.dropped && !trial_off12(TRIAL_PARTS12) &&
           wants_untiled12(g);
}

// Whether the device runs out of work, or is on its last batch and `soon` will.
// An open pass goes on in the next list, so one that a tiler draws is not cut for
// this.
int black_gpu_hungry12(const Gpu *g, int soon) {
    if (!g->recording || (g->rendering && !divides12(g)))
        return 0;
    // A slot is there again once its batch is done, though nobody retired it yet.
    if (g->held12 >= g->held_limit12 && vkGetFenceStatus(g->device, g->prior12[0]->ready) == VK_NOT_READY)
        return 0;
    unsigned busy = 0;
    for (unsigned i = g->held12; i-- && busy < 2;)
        busy += vkGetFenceStatus(g->device, g->prior12[i]->ready) == VK_NOT_READY;
    return busy <= (soon ? 1 : 0);
}

// An open pass goes on in the next list.
int black_gpu_passing12(const Gpu *g) { return g && g->rendering; }

// How many submitted batches the device has not finished.
uint32_t black_gpu_behind12(const Gpu *g) {
    uint32_t n = 0;
    if (g->pending && !g->recording && g->batch)
        n += vkGetFenceStatus(g->device, g->ready) == VK_NOT_READY;
    for (unsigned i = 0; i < g->held12; ++i)
        n += vkGetFenceStatus(g->device, g->prior12[i]->ready) == VK_NOT_READY;
    return n;
}

// Waiting for the older batch takes three steps, so that other threads can use
// the device during the second. They must leave that batch alone until then.
VkFence black_gpu_prior_fence12(const Gpu *g) {
    return g->held12 ? g->prior12[0]->ready : VK_NULL_HANDLE;
}

int black_gpu_await12(const Gpu *g, VkFence fence, uint64_t limit, uint64_t *elapsed) {
    uint64_t start = fence_clock();
    VkResult rc = fence ? vkWaitForFences(g->device, 1, &fence, VK_TRUE, limit) : VK_SUCCESS;
    *elapsed = fence_clock() - start;
    return rc;
}

void black_gpu_awaited12(Gpu *g, uint64_t elapsed) { g->wait_ns += elapsed; }

static Deferred12 *prior_slot(Gpu *g) {
    if (!g->pending || g->held12 >= g->held_limit12 || g->recording || g->copied || g->upscale ||
        g->secondary12 || g->slice_copies)
        return NULL;
#ifdef __APPLE__
    if (g->publish)
        return NULL;
#endif
#ifdef BLACK_DISPLAY
    if (g->deferred || g->completion_fd != NO_EXPORT || (g->display && (!g->local_gpu || !g->sync_fd)))
        return NULL;
#endif
    Deferred12 **slot = &g->prior12[g->held12];
    if (!*slot) {
        *slot = calloc(1, sizeof(**slot));
        if (!*slot || spare12(g, *slot)) {
            free_slot12(g, g->held12);
            return NULL;
        }
    }
    return *slot;
}

static void rotate_batch(Gpu *g, Deferred12 *d) {
    ROTATE12(g->pool, d->pool);
    ROTATE12(g->cmd, d->cmd);
    ROTATE12(g->splits11, d->splits);
    ROTATE12(g->ready, d->ready);
    if (g->draw)
        ROTATE12(g->draw->msaa, d->msaa);
    if (g->stats.time) {
        d->time->frame = g->stats.time->frame + 1;
        ROTATE12(g->stats.time, d->time);
    }
#ifdef BLACK_DISPLAY
    ROTATE12(g->imported, d->imported);
    ROTATE12(g->exported, d->exported);
#endif
    g->held_batch12[g->held12++] = g->batch;
    g->pending = 0;
}

int black_gpu_defer12(Gpu *g) {
    if (g->queries || g->flush11)
        return 0;
    Deferred12 *d = prior_slot(g);
    if (!d)
        return 0;
    if (g->stats.time && !g->stats.time->published)
        gpu_time_split(&g->stats);
    swap_retired11(g, d);
    swap_retired12(g, d);
    ROTATE12(g->geometry, d->geometry);
    if (g->material) {
        ROTATE12(g->material->uniforms12, d->uniforms);
        ROTATE12(g->material->raw12, d->raw);
    }
    rotate_batch(g, d);
    return 1;
}

// Lets the program record the next frame while the GPU draws this one. The
// frame before it has to finish first, so at most two are ever in flight.
static int finish_frame11(Gpu *g) {
    static int serial = -1;
    if (serial < 0) {
        const char *flag = getenv("BLACK_SERIAL_FRAMES11");
        serial = flag && !strcmp(flag, "1");
    }
    if (!overlaps11(g))
        return black_gpu_complete(g, 1);
    if (serial || (g->stats.time && !g->stats.time->published))
        return VK_SUCCESS;
    while (g->held12)
        CHECK(black_gpu_prior12(g, 1));
    if (g->flush11 == FLUSH_PENDING)
        return VK_SUCCESS;
    Deferred12 *d = prior_slot(g);
    if (!d)
        return VK_SUCCESS;
    d->eleven = 1;
    d->flushed = g->flush11 == FLUSH_PRESENT;
    g->flush11 = NO_FLUSH;
    ROTATE12(g->flush_fence11, d->flush_fence);
    ROTATE12(g->spare_cmd11, d->spare);
    swap_retired11(g, d);
    rotate_batch(g, d);
    return VK_SUCCESS;
}
#undef ROTATE12
