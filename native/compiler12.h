#pragma once
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>

// All pointers in a job refer to device-owned state. No guest/Rust slices,
// command buffers, descriptor batches or mutable draw state reach a worker.
typedef struct Job12 {
    Variant variant; // first: also the node in Pipeline12::variants
    Pipeline12 *owner;
    struct Job12 *next, *prev;
    struct Job12 *resident_next;
    enum { NOT_QUEUED12, QUEUED12, URGENT12 } place;
    atomic_int result, bound;
    enum Targets12 targets;
    int skewed; // Adds the pushed starts of the views.
    int drawn;
    // Request under the compiler lock until result publishes success.
    // Only the recorder updates the last actual bind after that.
    uint64_t batch;
} Job12;

// Compiled and dropped: a cold pipeline that nothing has bound yet.
enum { COLD12 = VK_INCOMPLETE };

typedef struct {
    uint64_t jobs, work, waits, blocked, longest, fast, optimized, optimization, fixed_jobs, fixed_ns;
} CompileStats12;

typedef struct Compiler12 {
    pthread_mutex_t lock, init;
    pthread_cond_t work, done;
    pthread_t threads[4];
    unsigned count;
    int initialized, stop;
    Job12 *head, *tail;
    Job12 *urgent; // The last of those at the head that a list is about to use.
    struct Link12 *first, *last;
    int optimizing;
    unsigned compiling;
    int persistent, saving;
    struct timespec deadline;
    time_t throttle;
    // Only the synchronous fixed-register caller uses these counters.
    unsigned fixed_failures, fixed_skipped;
    int fixed_stages, fixed_cutoff_seen;
    CompileStats12 stats;
} Compiler12;

#include "library12.h"

static uint64_t fence_clock(void);

// A submit also covers offscreen applications with no swap chain. Work is the
// sum of worker durations, not frame latency. Waits are only on the caller.
static void report_compiler12(Gpu *g, uint64_t submit) {
    Compiler12 *c = g->compiler12;
    if (!c || !g->pipeline_stats12)
        return;
    pthread_mutex_lock(&c->lock);
    CompileStats12 s = c->stats;
    c->stats = (CompileStats12){0};
    pthread_mutex_unlock(&c->lock);
    fprintf(stderr, "compat pso12-compile submit=%llu jobs=%llu work_ns=%llu waits=%llu wait_ns=%llu "
            "max_wait_ns=%llu fast=%llu optimized=%llu optimize_ns=%llu cache_bytes=%zu "
            "fixed_jobs=%llu fixed_ns=%llu\n",
            (unsigned long long)submit, (unsigned long long)s.jobs, (unsigned long long)s.work,
            (unsigned long long)s.waits, (unsigned long long)s.blocked, (unsigned long long)s.longest,
            (unsigned long long)s.fast, (unsigned long long)s.optimized,
            (unsigned long long)s.optimization, atomic_load_explicit(&g->cache_bytes12, memory_order_relaxed),
            (unsigned long long)s.fixed_jobs, (unsigned long long)s.fixed_ns);
}

static uint64_t waited12(Compiler12 *c, uint64_t start) {
    uint64_t ns = fence_clock() - start;
    c->stats.waits++;
    c->stats.blocked += ns;
    if (ns > c->stats.longest)
        c->stats.longest = ns;
    return ns;
}

static void counted12(Compiler12 *c, const Variant *v, uint64_t start) {
    c->stats.jobs++;
    c->stats.work += fence_clock() - start;
    c->stats.fast += !!(v && v->link);
}

static int compile_graphics12(Pipeline12 *p, Variant *v, const VkShaderModule *modules, VkPipelineCache cold);
static int compile_cold12(Job12 *job);
static VkPipelineShaderStageCreateInfo stage_info12(const Job12 *job, uint32_t i, VkShaderModule module);

static uint64_t mix12(uint64_t hash, const void *data, size_t bytes) {
    const uint8_t *in = data;
    for (size_t i = 0; i < bytes; ++i)
        hash = (hash ^ in[i]) * UINT64_C(0x100000001b3);
    return hash;
}

// The digest covers the shaders and their bindings only. Whatever else decides how the pipeline is
// made goes here: a cache of an earlier run that has it in another form is never written again.
static void cold_key12(const Job12 *job, uint64_t key[2]) {
    const Variant *v = &job->variant;
    const Pipeline12 *p = job->owner;
    memcpy(key, p->digest, 2 * sizeof(*key));
    uint32_t targets = job->targets;
    if (targets >= PARTIAL12) {
        const Partial12 *t = &p->partial[targets - PARTIAL12];
        targets = PARTIAL12 | t->absent << 8 | t->primary << 20;
    }
    const uint32_t state[] = {v->slots, v->instance_slots, v->manual_slots, v->stencil, v->depth, targets,
                              job->targets == JOINED12 ? (uint32_t)p->joined.depth : 0,
                              v->stencil ? (uint32_t)p->gpu->prime11.sticky_stencil : 0};
    // The states of the general converter only enter the key when set. That
    // keeps the entries that a device already has.
    const Graphics12 *r = &p->graphics;
    const size_t common = offsetof(Graphics12, wire);
    key[1] = mix12(key[1], r, common);
    if (r->wire || r->bias_clamp != 0 || r->hidden_samples || r->coverage || r->restart)
        key[1] = mix12(key[1], &r->wire, offsetof(Graphics12, logic) - common);
    if (r->logic)
        key[1] = mix12(key[1], &r->logic, sizeof(r->logic));
    key[1] = mix12(key[1], p->attrs, p->attributes * sizeof(*p->attrs));
    key[1] = mix12(key[1], state, sizeof(state));
    // A sparse input layout now uses consecutive Vulkan bindings. Give
    // just those pipelines a new disk entry so the driver can save them.
    if (v->slots & (v->slots + 1))
        key[1] = mix12(key[1], "packed", 6);
    if (job->skewed)
        key[1] = mix12(key[1], &job->skewed, sizeof(job->skewed));
    if (v->loose)
        key[1] = mix12(key[1], &v->loose, sizeof(v->loose));
    for (uint32_t mask = v->slots; mask; mask &= mask - 1) {
        unsigned slot = (unsigned)__builtin_ctz(mask);
        key[1] = mix12(key[1], &v->strides[slot], sizeof(v->strides[slot]));
        key[1] = mix12(key[1], &v->rates[slot], sizeof(v->rates[slot]));
    }
}

static int create_variant12(Job12 *job) {
    Pipeline12 *p = job->owner;
    if (p->stored[0])
        return compile_cold12(job);
    if (p->targets.samples)
        return compile_graphics12(p, &job->variant, p->modules, VK_NULL_HANDLE);
    VkComputePipelineCreateInfo info = {.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = stage_info12(job, 0, p->modules[0]), .layout = p->layout->handle};
    report_executable12(p->gpu, p->digest, &info, NULL);
    return vkCreateComputePipelines(p->gpu->device, p->gpu->cache12, 1, &info, NULL, &job->variant.pipeline);
}

static int compile_job12(Job12 *job) {
    int rc = create_variant12(job);
    return rc ? pipeline_failure12(job->owner, "compile", rc) : VK_SUCCESS;
}

// The default Vulkan pipeline cache is internally synchronized. Serialize
// only initialization. No worker can reach a mutable draw or descriptor set.
static void ensure_cache12(Gpu *g) {
    Compiler12 *c = g->compiler12;
    if (!c) {
        if (!g->cache12)
            open_cache12(g);
        return;
    }
    pthread_mutex_lock(&c->init);
    if (!c->initialized) {
        open_cache12(g);
        c->initialized = 1;
    }
    pthread_mutex_unlock(&c->init);
}

// Android may terminate a background application without tearing down its
// device. Checkpoint half a second after a burst, at most once per 30 s.
static void dirty_cache12(Compiler12 *c) {
    if (!c->persistent)
        return;
    clock_gettime(CLOCK_REALTIME, &c->deadline);
    c->deadline.tv_nsec += 500000000;
    if (c->deadline.tv_nsec >= 1000000000) {
        ++c->deadline.tv_sec;
        c->deadline.tv_nsec -= 1000000000;
    }
    if (c->deadline.tv_sec < c->throttle)
        c->deadline.tv_sec = c->throttle;
}

static void idle_worker12(Gpu *g, Compiler12 *c) {
    if (!c->deadline.tv_sec || c->saving || c->optimizing || c->compiling) {
        pthread_cond_wait(&c->work, &c->lock);
        return;
    }
    struct timespec deadline = c->deadline;
    if (pthread_cond_timedwait(&c->work, &c->lock, &deadline) != ETIMEDOUT ||
        c->head || c->first || c->stop || c->compiling || c->optimizing || c->saving ||
        deadline.tv_sec != c->deadline.tv_sec || deadline.tv_nsec != c->deadline.tv_nsec)
        return;
    c->deadline.tv_sec = 0;
    c->throttle = deadline.tv_sec + 30;
    c->saving = 1;
    pthread_mutex_unlock(&c->lock);
    save_cache12(g);
    checkpoint_cold12(g);
    pthread_mutex_lock(&c->lock);
    c->saving = 0;
}

// A thread starts on the cores of its creator. When those are only some of the
// device's, they are the fast ones kept for the program, so compile elsewhere.
static void leave_creator_cores12(void) {
#ifdef __linux__
    cpu_set_t own, rest;
    if (sched_getaffinity(0, sizeof(own), &own))
        return;
    CPU_ZERO(&rest);
    const long count = sysconf(_SC_NPROCESSORS_CONF);
    for (long i = 0; i < count && i < CPU_SETSIZE; ++i)
        if (!CPU_ISSET(i, &own))
            CPU_SET(i, &rest);
    if (CPU_COUNT(&rest))
        sched_setaffinity(0, sizeof(rest), &rest);
#endif
}

// The queue has first what lists are about to use, in the order they asked for
// it, and then the rest. All of this happens under the lock.
static void enter_queue12(Compiler12 *c, Job12 *job, int urgent) {
    Job12 *prev = urgent ? c->urgent : c->tail;
    job->prev = prev;
    job->next = prev ? prev->next : c->head;
    *(prev ? &prev->next : &c->head) = job;
    *(job->next ? &job->next->prev : &c->tail) = job;
    if (urgent)
        c->urgent = job;
    job->place = urgent ? URGENT12 : QUEUED12;
}

static void leave_queue12(Compiler12 *c, Job12 *job) {
    *(job->prev ? &job->prev->next : &c->head) = job->next;
    *(job->next ? &job->next->prev : &c->tail) = job->prev;
    if (c->urgent == job)
        c->urgent = job->prev;
    job->place = NOT_QUEUED12;
}

// Successful cold jobs stay allocated until the compiler has stopped and
// the device is destroyed. A job can re-enter only after drop_idle12 unlinks it.
static void resident_job12(Gpu *g, Job12 *job) {
    atomic_fetch_add_explicit(&g->built12, 1, memory_order_relaxed);
    Job12 *head = atomic_load_explicit(&g->ready_jobs12, memory_order_relaxed);
    do {
        job->resident_next = head;
    } while (!atomic_compare_exchange_weak_explicit(&g->ready_jobs12, &head, job, memory_order_release,
                                                    memory_order_relaxed));
}

// Publishes what a thread compiled, under the lock.
static void built_variant12(Gpu *g, Compiler12 *c, Job12 *job, int result, uint64_t start) {
    if (!result && job->owner->stored[0])
        resident_job12(g, job);
    if (!result || result == COLD12)
        dirty_cache12(c);
    if (start)
        counted12(c, &job->variant, start);
    atomic_store_explicit(&job->result, result, memory_order_release);
}

static void *compile_worker12(void *arg) {
    Gpu *g = arg;
#ifdef __linux__
    pthread_setname_np(pthread_self(), "black-pipelines");
#endif
    Compiler12 *c = g->compiler12;
    leave_creator_cores12();
    ensure_cache12(g);
    pthread_mutex_lock(&c->lock);
    for (;;) {
        while (!c->head && (!c->first || c->optimizing) && !c->stop)
            idle_worker12(g, c);
        if (!c->head && c->stop)
            break;
        uint64_t start = g->pipeline_stats12 ? fence_clock() : 0;
        if (!c->head) {
            // At most one worker spends time on optional link optimization.
            // Keep the other available for the first use of a new PSO.
            Link12 *link = c->first;
            c->first = link->next;
            if (!c->first)
                c->last = NULL;
            c->optimizing = 1;
            pthread_mutex_unlock(&c->lock);
            VkPipeline replacement = VK_NULL_HANDLE;
            VkResult rc = link_graphics12(g, link, VK_PIPELINE_CREATE_LINK_TIME_OPTIMIZATION_BIT_EXT,
                                          &replacement);
            if (!rc)
                atomic_store_explicit(&link->optimized, replacement, memory_order_release);
            release_link12(g, link);
            pthread_mutex_lock(&c->lock);
            c->optimizing = 0;
            if (!rc)
                dirty_cache12(c);
            if (start) {
                c->stats.optimized += !rc;
                c->stats.optimization += fence_clock() - start;
            }
            continue;
        }
        Job12 *job = c->head;
        leave_queue12(c, job);
        ++c->compiling;
        pthread_mutex_unlock(&c->lock);
        int result = compile_job12(job);
        pthread_mutex_lock(&c->lock);
        VkPipeline discard = VK_NULL_HANDLE;
        if (!result && job->owner->stored[0] && !atomic_load(&job->bound)) {
            discard = job->variant.pipeline;
            job->variant.pipeline = VK_NULL_HANDLE;
            result = COLD12;
        }
        --c->compiling;
        built_variant12(g, c, job, result, start);
        pthread_cond_broadcast(&c->done);
        if (discard) {
            // Another request can already be rebuilding this job.
            pthread_mutex_unlock(&c->lock);
            vkDestroyPipeline(g->device, discard, NULL);
            pthread_mutex_lock(&c->lock);
        }
    }
    pthread_mutex_unlock(&c->lock);
    return NULL;
}

static void start_compiler12(Gpu *g) {
    Compiler12 *c = calloc(1, sizeof(*c));
    if (!c)
        return;
    if (pthread_mutex_init(&c->lock, NULL))
        goto fail;
    if (pthread_mutex_init(&c->init, NULL))
        goto lock;
    if (pthread_cond_init(&c->work, NULL))
        goto init;
    if (pthread_cond_init(&c->done, NULL))
        goto work;
    // A previous allocation failure may already have opened a synchronous cache.
    c->initialized = !!g->cache12;
    c->persistent = pipelines_persist12();
    g->compiler12 = c;
    const char *threads = getenv("BLACK_PIPELINE_THREADS");
    unsigned limit = threads && threads[0] >= '0' && threads[0] <= '4' && !threads[1] ? threads[0] - '0' : 2;
    while (c->count < limit && !pthread_create(&c->threads[c->count], NULL, compile_worker12, g))
        ++c->count;
    return;
work:
    pthread_cond_destroy(&c->work);
init:
    pthread_mutex_destroy(&c->init);
lock:
    pthread_mutex_destroy(&c->lock);
fail:
    free(c);
}

// The device is not yet visible to recording threads. Restore the driver's
// libraries in parallel with root signature setup and DXIL translation.
void black_preload12(Gpu *g, const uint8_t seed[32]) {
    if (!g->device || g->compiler12 || g->cache12)
        return;
    memcpy(g->cache_seed12, seed, sizeof(g->cache_seed12));
    start_compiler12(g);
}

static void stop_compiler12(Gpu *g) {
    Compiler12 *c = g->compiler12;
    if (!c)
        return;
    pthread_mutex_lock(&c->lock);
    // Nothing will bind what the queue still holds of the cold pipelines.
    for (Job12 *job = c->head, *next; job; job = next) {
        next = job->next;
        if (job->owner->stored[0])
            leave_queue12(c, job);
    }
    c->stop = 1;
    pthread_cond_broadcast(&c->work);
    pthread_mutex_unlock(&c->lock);
    for (unsigned i = 0; i < c->count; ++i)
        pthread_join(c->threads[i], NULL);
    while (c->first) {
        Link12 *link = c->first;
        c->first = link->next;
        release_link12(g, link);
    }
    report_compiler12(g, 0);
    if (c->fixed_cutoff_seen)
        fprintf(stderr, "compat fixed-gpl stages_rc=%d consecutive=%u skipped=%u\n",
                VK_ERROR_UNKNOWN, (unsigned)FIXED_FAILURE_LIMIT, c->fixed_skipped);
    pthread_cond_destroy(&c->done);
    pthread_cond_destroy(&c->work);
    pthread_mutex_destroy(&c->init);
    pthread_mutex_destroy(&c->lock);
    free(c);
    g->compiler12 = NULL;
}

// Fixed-register shaders arrive at their first bind. Vulkan keys the
// executable by all stages and fixed state. Seed the disk shard with the
// first SPIR-V module to isolate workloads on eager-restoring drivers.
static uint64_t prepare_fixed12(Gpu *g, const uint32_t *words, size_t bytes) {
    uint64_t start = g->pipeline_stats12 ? fence_clock() : 0;
    if (!g->compiler12) {
#if defined(BLACK_DISK_CACHE) || defined(BLACK_DISPLAY)
        if (!g->cache12 && words && bytes)
            black_cache_seed12(words, bytes, g->cache_seed12);
#else
        (void)words;
        (void)bytes;
#endif
        start_compiler12(g);
    }
    ensure_cache12(g);
    return start;
}

static void count_sync12(Gpu *g, Variant *v, uint64_t start, int fixed) {
    Compiler12 *c = g->compiler12;
    if (c && (start || c->persistent)) {
        pthread_mutex_lock(&c->lock);
        if (start) {
            counted12(c, v, start);
            uint64_t ns = waited12(c, start);
            if (fixed) {
                ++c->stats.fixed_jobs;
                c->stats.fixed_ns += ns;
            }
        }
        dirty_cache12(c);
        pthread_cond_signal(&c->work);
        pthread_mutex_unlock(&c->lock);
    }
}

static VkResult fixed_graphics12(Gpu *g, Variant *v, const VkGraphicsPipelineCreateInfo *info,
                                 const uint32_t *words, size_t bytes) {
    uint64_t start = prepare_fixed12(g, words, bytes);
    VkResult rc = graphics_executable12(g, v, info, NULL);
    count_sync12(g, v, start, 1);
    return rc;
}

static VkResult fixed_compute12(Gpu *g, const VkComputePipelineCreateInfo *info, VkPipeline *out,
                                const uint32_t *words, size_t bytes) {
    uint64_t start = prepare_fixed12(g, words, bytes);
    VkResult rc = vkCreateComputePipelines(g->device, g->cache12, 1, info, NULL, out);
    count_sync12(g, NULL, start, 1);
    return rc;
}

static int submit_variant12(Pipeline12 *p, Variant *v) {
    Gpu *g = p->gpu;
    Job12 *job = (Job12 *)v;
    job->owner = p;
    atomic_init(&job->result, VK_NOT_READY);
    atomic_init(&job->bound, 0);
    if (!g->compiler12) {
        // MoltenVK compiles *all* cached Metal libraries during restoration.
        // Isolate workloads before publishing the cache key to either worker.
        if (!g->cache12)
            memcpy(g->cache_seed12, p->digest, sizeof(g->cache_seed12));
        start_compiler12(g);
    }
    Compiler12 *c = g->compiler12;
    if (!c || !c->count) {
        uint64_t start = g->pipeline_stats12 ? fence_clock() : 0;
        ensure_cache12(g);
        int result = compile_job12(job);
        count_sync12(g, v, start, 0);
        if (!result && p->stored[0])
            resident_job12(g, job);
        atomic_store(&job->result, result);
        return result;
    }
    if (p->stored[0]) {
        uint64_t key[2];
        cold_key12(job, key);
        const uint32_t state = indexed12(g, key);
        // Build what an earlier run drew before something waits for it.
        if (state & DRAWN12 && atomic_load_explicit(&g->built12, memory_order_relaxed) < g->live_pipelines12) {
            job->batch = g->batch;
            atomic_store(&job->bound, 1);
        } else if (state & SAVED12) {
            atomic_store(&job->result, COLD12);
            return VK_SUCCESS;
        }
        if (g->pipeline_stats12 && !(state & SAVED12))
            fprintf(stderr, "compat pso12-new digest=%016llx state=%016llx stages=%u later=%d targets=%d skewed=%d "
                    "slots=%x strides=%u,%u,%u,%u widths=%u,%u,%u,%u\n",
                    (unsigned long long)key[0], (unsigned long long)key[1], p->stage_count, p->variants != v,
                    (int)job->targets, job->skewed, v->slots, v->strides[0], v->strides[1], v->strides[2],
                    v->strides[3], v->widths[0], v->widths[1], v->widths[2], v->widths[3]);
    }
    pthread_mutex_lock(&c->lock);
    enter_queue12(c, job, 0);
    pthread_cond_signal(&c->work);
    pthread_mutex_unlock(&c->lock);
    return VK_SUCCESS;
}

// Builds a cold variant that something is about to need, without waiting.
// Any thread may ask for it, and the first to ask is served first.
static void warm_variant12(Variant *v) {
    Job12 *job = (Job12 *)v;
    Compiler12 *c = job->owner->gpu->compiler12;
    int result = atomic_load_explicit(&job->result, memory_order_acquire);
    if ((result != COLD12 && result != VK_NOT_READY) || !c || !c->count)
        return;
    pthread_mutex_lock(&c->lock);
    result = atomic_load_explicit(&job->result, memory_order_acquire);
    // A worker may already have taken the job. Keep its result without
    // putting a second copy on the queue.
    if (result == COLD12 || result == VK_NOT_READY) {
        job->batch = atomic_load_explicit(&job->owner->gpu->warm_batch12, memory_order_relaxed);
        atomic_store(&job->bound, 1);
    }
    if (result == COLD12 || job->place == QUEUED12) {
        if (job->place)
            leave_queue12(c, job);
        enter_queue12(c, job, 1);
        atomic_store(&job->result, VK_NOT_READY);
        pthread_cond_signal(&c->work);
    }
    pthread_mutex_unlock(&c->lock);
}

// A program selects the pipeline in a list that the device gets later.
void black_warm_pipeline12(Pipeline12 *p) {
    if (p && p->first && p->stored[0])
        warm_variant12(&p->first->variant);
}

// Every pipeline holds device memory, and a driver runs out of room for them long
// before a long game stops showing new ones. Drop those that nothing has bound
// for longest: the pipeline store rebuilds one without compiling its shaders.
typedef struct {
    Job12 *job;
    uint64_t batch;
} Idle12;

static int compare_idle12(const void *a, const void *b) {
    const uint64_t x = ((const Idle12 *)a)->batch, y = ((const Idle12 *)b)->batch;
    return (x > y) - (x < y);
}

static void drop_idle12(Gpu *g, uint32_t keep) {
    if (atomic_load_explicit(&g->built12, memory_order_relaxed) <= keep)
        return;
    // Count only after detaching. A burst of completions between the
    // threshold check and the exchange must also fit in the selection.
    Job12 *ready = atomic_exchange_explicit(&g->ready_jobs12, NULL, memory_order_acquire);
    while (ready) {
        Job12 *next = ready->resident_next;
        ready->resident_next = g->resident_jobs12;
        g->resident_jobs12 = ready;
        ready = next;
    }
    const uint32_t capacity = atomic_load_explicit(&g->built12, memory_order_relaxed);
    Idle12 *idle = malloc(capacity * sizeof(*idle));
    if (!idle)
        return;
    uint32_t live = 0, count = 0;
    Job12 **link = &g->resident_jobs12;
    while (*link) {
        Job12 *job = *link;
        if (!atomic_load_explicit(&job->result, memory_order_acquire)) {
            ++live;
            const uint64_t batch = job->batch;
            if (batch + g->idle_batches12 <= g->batch && !in_flight(g, batch) &&
                (!g->draw || g->draw->active != &job->variant)) {
                idle[count++] = (Idle12){job, batch};
                *link = job->resident_next;
                continue;
            }
        }
        link = &job->resident_next;
    }
    uint32_t dropped = live > keep ? live - keep : 0;
    if (dropped >= count)
        dropped = count;
    else if (dropped == 1) {
        for (uint32_t i = 1; i < count; ++i)
            if (idle[i].batch < idle[0].batch) {
                Idle12 old = idle[0];
                idle[0] = idle[i];
                idle[i] = old;
            }
    } else if (dropped)
        qsort(idle, count, sizeof(*idle), compare_idle12);
    for (uint32_t i = dropped; i < count; ++i) {
        Job12 *job = idle[i].job;
        job->resident_next = g->resident_jobs12;
        g->resident_jobs12 = job;
    }
    for (uint32_t i = 0; i < dropped; ++i) {
        Job12 *job = idle[i].job;
        vkDestroyPipeline(g->device, job->variant.pipeline, NULL);
        job->variant.pipeline = VK_NULL_HANDLE;
        atomic_store(&job->bound, 0);
        atomic_store(&job->result, COLD12);
    }
    free(idle);
    if (!dropped)
        return;
    atomic_fetch_sub_explicit(&g->built12, dropped, memory_order_relaxed);
    if (g->pipeline_stats12)
        fprintf(stderr, "compat vk12 pipelines live=%u dropped=%u\n", live, dropped);
}

static int wait_variant12(Variant *v);

// The driver has no room for another pipeline. Free some and try once more.
static int retry_variant12(Variant *v, int result) {
    Job12 *job = (Job12 *)v;
    Gpu *g = job->owner->gpu;
    if ((result != VK_ERROR_TOO_MANY_OBJECTS && result != VK_ERROR_OUT_OF_DEVICE_MEMORY) ||
        !job->owner->stored[0] || g->dropped12 == g->batch)
        return result;
    g->dropped12 = g->batch;
    uint32_t live = atomic_load_explicit(&g->built12, memory_order_relaxed);
    fprintf(stderr, "compat vk12 pipelines full rc=%d live=%u\n", result, live);
    drop_idle12(g, live / 2);
    atomic_store(&job->result, COLD12);
    return wait_variant12(v);
}

// Something is drawn with the pipeline for the first time.
__attribute__((cold, noinline))
static void remember12(Job12 *job) {
    job->drawn = 1;
    if (!job->owner->stored[0])
        return;
    uint64_t key[2];
    cold_key12(job, key);
    drawn12(job->owner->gpu, key);
}

static int finish_variant12(Variant *v) {
    Job12 *job = (Job12 *)v;
    int result = atomic_load_explicit(&job->result, memory_order_acquire);
    if (result != VK_NOT_READY && result != COLD12)
        return retry_variant12(v, result);
    atomic_store(&job->bound, 1);
    Gpu *g = job->owner->gpu;
    Compiler12 *c = g->compiler12;
    uint64_t start = g->pipeline_stats12 ? fence_clock() : 0;
    pthread_mutex_lock(&c->lock);
    result = atomic_load_explicit(&job->result, memory_order_acquire);
    if (job->place || result == COLD12) {
        // No worker has it yet, and this thread has nothing else to do.
        if (job->place)
            leave_queue12(c, job);
        atomic_store(&job->result, VK_NOT_READY);
        ++c->compiling;
        pthread_mutex_unlock(&c->lock);
        result = compile_job12(job);
        pthread_mutex_lock(&c->lock);
        --c->compiling;
        built_variant12(g, c, job, result, start);
    }
    // A worker that finished before this bind may have dropped the pipeline.
    while ((result = atomic_load_explicit(&job->result, memory_order_acquire)) == VK_NOT_READY)
        pthread_cond_wait(&c->done, &c->lock);
    if (start)
        waited12(c, start);
    pthread_mutex_unlock(&c->lock);
    return result == COLD12 ? finish_variant12(v) : retry_variant12(v, result);
}

static int wait_variant12(Variant *v) {
    int rc = finish_variant12(v);
    if (!rc) {
        Job12 *job = (Job12 *)v;
        // Both compute and graphics can select their variant before begin().
        job->batch = open_batch(job->owner->gpu);
        if (!job->drawn)
            remember12(job);
    }
    return rc;
}

// Creation-only replay tests have no bind at which to observe driver errors.
int black_wait_pipeline12(Pipeline12 *p) {
    return wait_variant12(p->variants);
}
