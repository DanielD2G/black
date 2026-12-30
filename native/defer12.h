// The queue is ordered. Keep the submitted batches alive while their successor
// records. Everything writable by the host belongs to one slot.
typedef struct Deferred12 {
    Commands12 commands;
    VkCommandBuffer cmd;
    VkFence ready;
    struct Geometry *geometry;
    Multisample msaa;
    struct Uniforms12 *uniforms;
    struct Raw12 *raw;
    GpuTime *time;
    Splits11 splits;
    // D3D11 keeps one set of buffers. Only what waits for a fence has a pair.
    int eleven, flushed, midframe;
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

static int held_material11(const Gpu *g) {
    return g->held12 && g->prior12[0]->eleven;
}

static int releases_after_flush11(const Gpu *g) {
    return held_material11(g) && g->prior12[0]->midframe && g->prior12[0]->resource_count;
}

// A release or rename can follow Flush before the next draw. Keep the
// old object with its last reader, even when a new batch is recording.
static int retire_resource(Gpu *g, const Resource *r) {
    struct Material *m = g->material;
    Deferred12 *d = held_material11(g) && g->held_batch12[0] == r->referenced ? g->prior12[0] : NULL;
    Resource **objects = d ? &d->resources : &m->retired;
    uint32_t *count = d ? &d->resource_count : &m->retired_count;
    uint32_t *capacity = d ? &d->resource_capacity : &m->retired_capacity;
    if (*count == *capacity) {
        uint32_t cap = *capacity ? 2 * *capacity : 16;
        Resource *next = realloc(*objects, cap * sizeof(*next));
        if (!next)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        *objects = next;
        *capacity = cap;
    }
    (*objects)[(*count)++] = *r;
    return VK_SUCCESS;
}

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
    close_pool12(g->device, &d->commands);
    vkDestroyCommandPool(g->device, d->msaa.pool, NULL);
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
    if (fence && submit_queue12(g->driver12, g->queue, NULL, fence)) {
        await_fence12(g->driver12, fence);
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
    await_fence12(g->driver12, fence);
    if (g->mark_count12 < MARKS12 && !vkResetFences(g->device, 1, &fence))
        g->marks12[g->mark_count12++] = fence;
    else
        vkDestroyFence(g->device, fence, NULL);
}

static int spare12(Gpu *g, Deferred12 *d) {
    CHECK(open_pool12(g, pool_way12(), &d->commands));
    d->cmd = d->commands.cmds[0];
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    CHECK(vkCreateFence(g->device, &fence, NULL, &d->ready));
    if (g->stats.time) {
        d->time = calloc(1, sizeof(*d->time));
        if (!d->time)
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        // Query pools and counters are private to the slot. The clock and
        // sampling policy must be the same whichever slot records next.
        const GpuTime *source = g->stats.time;
        d->time->owner = source->owner;
        d->time->device = source->device;
        d->time->mask = source->mask;
        d->time->period = source->period;
        d->time->calibrate = source->calibrate;
        d->time->report_every = source->report_every;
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

static void end_loans_of12(Gpu *g, struct Geometry *geo, const Heap12 *h) {
    for (unsigned p = 0; geo && p < GEOMETRY_PARTS && h->lent; ++p)
        for (unsigned i = 0; geo->parts[p] && i < GEOMETRY_BUFFERS; ++i)
            if (geo->parts[p][i].page && geo->parts[p][i].page->heap == h)
                drop_upload12(g, &geo->parts[p][i]);
}

static void end_loans12(Gpu *g, const Heap12 *h) {
    end_loans_of12(g, g->geometry, h);
    for (unsigned i = 0; i < HELD12; ++i)
        if (g->prior12[i])
            end_loans_of12(g, g->prior12[i]->geometry, h);
}

// Retires the oldest batch, if any waits for its fence.
int black_gpu_prior12(Gpu *g, int wait) {
    if (!g->held12)
        return VK_SUCCESS;
    Deferred12 *d = g->prior12[0];
    VkResult status = fence_status12(g->driver12, g->device, d->ready);
    uint64_t elapsed = 0;
    if (status == VK_NOT_READY && wait) {
        uint64_t start = fence_clock();
        status = wait_fence12(g->driver12, g->device, d->ready, 5000000000ULL);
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
           wants_untiled12(g) && !measured12(g);
}

static VkResult prior_status12(const Gpu *g, unsigned at) {
    return fence_status12(g->driver12, g->device, g->prior12[at]->ready);
}

// A signal after a long offscreen pass is a useful submission boundary.
// A later wait for it would otherwise drain every list merged after it.
// Only end passes that keep their results and can rotate to another slot.
int black_gpu_long_pass12(const Gpu *g) {
    return g && g->recording && (g->rendering == 1 || g->rendering == 2) &&
           g->tiles.load.draws >= 1024 && !g->tiles.discard && !g->tiles.dropped &&
           !g->queries && !g->copied && !g->secondary12 && !g->slice_copies && !g->upscale;
}

// Whether the device has at most the requested number of unfinished batches.
// An open pass goes on in the next list, so one that a tiler draws is not cut for
// this.
int black_gpu_hungry12(const Gpu *g, unsigned reserve) {
    if (!g->recording || (g->rendering && !divides12(g)))
        return 0;
    // A slot is there again once its batch is done, though nobody retired it yet.
    if (g->held12 >= g->held_limit12 && prior_status12(g, 0) == VK_NOT_READY)
        return 0;
    unsigned busy = 0;
    for (unsigned i = g->held12; i-- && busy <= reserve;)
        busy += prior_status12(g, i) == VK_NOT_READY;
    return busy <= reserve;
}

// An open pass goes on in the next list.
int black_gpu_passing12(const Gpu *g) { return g && g->rendering; }

// How many submitted batches the device has not finished.
uint32_t black_gpu_behind12(const Gpu *g) {
    uint32_t n = 0;
    if (g->pending && !g->recording && g->batch)
        n += fence_status12(g->driver12, g->device, g->ready) == VK_NOT_READY;
    for (unsigned i = 0; i < g->held12; ++i)
        n += prior_status12(g, i) == VK_NOT_READY;
    return n;
}

// Waiting for the older batch takes three steps, so that other threads can use
// the device during the second. They must leave that batch alone until then.
VkFence black_gpu_prior_fence12(const Gpu *g) {
    return g->held12 ? g->prior12[0]->ready : VK_NULL_HANDLE;
}

int black_gpu_await12(const Gpu *g, VkFence fence, uint64_t limit, uint64_t *elapsed) {
    uint64_t start = fence_clock();
    VkResult rc = fence ? wait_fence12(g->driver12, g->device, fence, limit) : VK_SUCCESS;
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
    ROTATE12(g->commands12, d->commands);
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

// Record the next batch while this one executes. Retire its predecessor
// first so at most two are ever in flight, even with repeated Flush calls.
static int defer_batch11(Gpu *g, int resume) {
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
    if (!resume && g->flush11 == FLUSH_PENDING)
        return VK_SUCCESS;
    Deferred12 *d = prior_slot(g);
    if (!d)
        return VK_SUCCESS;
    d->eleven = 1;
    d->midframe = resume;
    // Only the Present continuation submitted both fences. A standalone
    // Flush already has its submitted fence in ready, like any other batch.
    d->flushed = g->flush11 == FLUSH_PRESENT;
    g->flush11 = NO_FLUSH;
    ROTATE12(g->flush_fence11, d->flush_fence);
    ROTATE12(g->spare_cmd11, d->spare);
    swap_retired11(g, d);
    rotate_batch(g, d);
    return VK_SUCCESS;
}

static int finish_frame11(Gpu *g) { return defer_batch11(g, 0); }
#undef ROTATE12

// A thread of the caller makes the driver's calls from here on, see black_drive12.
// Null with BLACK_DRIVER12=0 or without memory. Nothing may be recorded yet.
Driver12 *black_hire_driver12(Gpu *g) {
    start_meter12(g);
    const char *flag = getenv("BLACK_DRIVER12");
    if ((flag && !strcmp(flag, "0")) || g->driver12 || g->recording || g->pending || g->held12)
        return NULL;
    Commands12 commands;
    if (!(g->driver12 = new_driver12()))
        return NULL;
    if (open_pool12(g, pool_way12(), &commands)) {
        close_pool12(g->device, &commands);
        free_driver12(g->driver12);
        return g->driver12 = NULL;
    }
    close_pool12(g->device, &g->commands12);
    g->commands12 = commands;
    g->cmd = commands.cmds[0];
    fprintf(stderr, "D3D12 driver calls from a thread of their own\n");
    return g->driver12;
}

// Ends that thread once the driver has everything. Only the end of the device
// may follow.
void black_dismiss_driver12(Gpu *g) {
    if (g->driver12)
        stop_driver12(g->driver12);
}
