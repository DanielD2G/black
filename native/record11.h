#pragma once
#include <pthread.h>
#include <stdatomic.h>
#ifdef __linux__
#include <sched.h>
#endif

// A D3D11 pass is written down as a list of operations before any of it becomes
// Vulkan commands. A short pass is recorded in place when it ends. A long one
// goes to a second thread, so that the thread that runs the game does not wait
// for the driver. BLACK_RECORD_THREAD11 selects it:
//   0  never.
//   1  passes with many draws. The default.
//   2  every pass, for tests.
//
// The second thread puts the whole pass, from its begin to its end, in a
// primary buffer of its own, and the batch is submitted as all of its buffers
// in order. The attachments are loaded and stored as before. A secondary buffer
// would do that too, but older Adreno drivers give up the low resolution depth
// test for a pass that has one, and a primary always shows them the whole pass.
//
// Whatever an operation names must stay as it is until the batch finishes. The
// rules for that are the ones of a recorded command, see in_flight. The thread
// only reads immutable parts of Gpu and Variant besides the operations.
static int record_mode11(void) {
    static int mode = -1;
    if (mode < 0) {
        const char *flag = getenv("BLACK_RECORD_THREAD11");
        mode = flag && *flag >= '0' && *flag <= '2' && !flag[1] ? *flag - '0' : 1;
    }
    return mode;
}

// A run of prime11.h stays in the ring until its last draw is known, because
// its color goes after all of its depth. The ring must hold the longest one with
// room to spare.
enum { RING11 = 4 << 20, HELD11 = 2048, SPLIT_DRAWS11 = 64, SEND_DRAWS11 = 128 };

typedef struct {
    enum { SKIP11, OPEN11, RUN11, END_RUN11, DRAW_OP11, CLEAR11, STAMP11, CLOSE11 } kind;
    uint32_t bytes;
} Op11;

// The two timestamps around a pass that trial11.h measures.
typedef struct {
    VkQueryPool pool;
    uint32_t first;
} TrialMark11;

typedef struct {
    Op11 op;
    unsigned slot, clears;
    Splits11 *splits; // Null when the pass goes in the buffer of the batch.
    GpuMark mark;
    TrialMark11 trial;
    VkRenderPass pass;
    VkFramebuffer fb;
    VkRect2D area;
    VkClearValue values[MAX_COLORS11 + 1];
    uint32_t exam;
} OpenOp11;

// The draws up to END_RUN11. When primed, their depth goes first.
typedef struct RunOp11 {
    Op11 op;
    uint32_t primed, settled; // The stencil goes first as well.
} RunOp11;

typedef struct {
    Op11 op;
    const Variant *variant;
    VkPipeline pipeline;
    VkDescriptorSet set;
    VkPipelineLayout layout;
    float viewport[6];
    VkRect2D scissor;
    uint32_t factors[4], cull, ccw, masks_ref, first, count, instances, instance;
    uint32_t format, offset_count; // Without a format there are no indices.
    int32_t base;
    Bound indices, vertices[]; // One for each slot of the variant. The dynamic offsets follow.
} DrawOp11;

typedef struct {
    Op11 op;
    VkClearAttachment clear;
    VkClearRect rect;
} ClearOp11;

typedef struct {
    Op11 op;
    uint32_t index;
    VkQueryPool pool;
} StampOp11;

// Turns operations into commands.
typedef struct {
    Recorder *out;
    Splits11 *splits;
    GpuMark mark;
    TrialMark11 trial;
    int primed, settled; // Inside a primed run. Only the depth is there, and maybe the stencil,
    uint64_t run; // and the color starts again from here.
} Player11;

static void flush_prime11(Gpu *g);
static int open_seed11(Gpu *g, const Opening11 *o);
static void load_seed11(struct Record11 *q, int slot);
static void break_seed11(Gpu *g);
static void close_seed11(Gpu *g);
static int begin_trial11(Gpu *g, VkFramebuffer pass, TrialMark11 *mark);
static void free_trials11(struct Record11 *q);

struct Record11 {
    uint8_t *ring;
    // Positions grow forever. The draw thread writes up to `write` and has
    // given away what comes before `sent`.
    uint64_t write, sent, room;
    OpenOp11 *open; // Until part of the pass is recorded.
    unsigned draws, unsent;
    int threaded, busy;
    // What was best for each run of a pass, for the next time that it comes.
    VkFramebuffer pass;
    unsigned runs;
    struct { VkFramebuffer pass; unsigned run, primed; } verdicts[64];
    struct Trial11 *trials;
    struct Seed11 *seed;
    int first_pays; // As far as the trial of the pass can tell.
    uint64_t wait_ns;
    Player11 inline_player;
    pthread_t thread;
    int started;
    pthread_mutex_t lock;
    pthread_cond_t work, done;
    _Alignas(128) _Atomic uint64_t head;
    atomic_int waiting, stop;
    _Alignas(128) _Atomic uint64_t tail;
    atomic_int sleeping, error;
    // Only the recording thread, or the other one once the ring is empty.
    _Alignas(128) Recorder recorder;
    unsigned passes;
    uint64_t busy_ns;
};

static void use_variant(const Gpu *g, Recorder *r, const Variant *v, VkPipeline pipeline, DrawPart11 part,
                        uint32_t cull, uint32_t ccw, const uint32_t *factors, uint32_t masks_ref) {
    int changed = r->pipeline != pipeline;
    if (changed) {
        r->pipeline = pipeline;
        ++r->pipelines;
        vkCmdBindPipeline(r->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
        if (r->stepped && !v->loose) {
            memset(r->strides, 0, sizeof(r->strides));
            r->stepped = 0;
        }
    }
    if ((v->role11 == ROLE_PRIMED || v->sticky11) && (changed || r->part11 != part))
        use_part11(g, r->cmd, v, r->part11 = part);
    if (v->stencil) {
        uint32_t diff = changed ? UINT32_MAX : r->stencil_masks_ref ^ masks_ref;
        if (diff & 0xff)
            vkCmdSetStencilCompareMask(r->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, masks_ref & 255);
        if (diff & 0xff00)
            vkCmdSetStencilWriteMask(r->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, (masks_ref >> 8) & 255);
        if (diff & 0xff0000)
            vkCmdSetStencilReference(r->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, masks_ref >> 16);
        r->stencil_masks_ref = masks_ref;
    }
    if (g->tiles.cull && !r->static_cull) {
        if (changed || r->cull != cull)
            g->tiles.cull(r->cmd, r->cull = cull);
        if (changed || r->ccw != ccw) {
            r->ccw = ccw;
            g->tiles.front(r->cmd, ccw ? VK_FRONT_FACE_COUNTER_CLOCKWISE : VK_FRONT_FACE_CLOCKWISE);
        }
    }
    if (v->dynamic_blend && factors && (changed || memcmp(r->factors, factors, sizeof(r->factors)))) {
        memcpy(r->factors, factors, sizeof(r->factors));
        vkCmdSetBlendConstants(r->cmd, r->factors);
    }
}

// The one of the draw thread. State survives render pass changes within a command buffer.
static Recorder *batch_recorder(Gpu *g) {
    Recorder *r = &g->draw->recorder;
    if (r->batch != g->batch || r->cmd != g->cmd) {
        uint32_t pipelines = r->pipelines;
        memset(r, 0, sizeof(*r));
        r->pipelines = pipelines;
        r->batch = g->batch;
        r->cmd = g->cmd;
        if (g->material)
            g->material->dirty = 1;
    }
    return r;
}

static void play_draw11(const Gpu *g, Recorder *r, const DrawOp11 *d, DrawPart11 part) {
    const Variant *v = d->variant;
    uint32_t masks_ref = writes_stencil11(part) ? d->masks_ref : d->masks_ref & ~0xff00u;
    VkPipeline pipeline = first_part11(part) && v->first11 ? v->first11 : d->pipeline;
    use_variant(g, r, v, pipeline, part, d->cull, d->ccw, d->factors, masks_ref);
    int depth = part == DRAW_DEPTH11 || part == DRAW_DEPTH_STENCIL11;
    int kept = 0;
    if (r->exam) {
        int whole = part == DRAW_WHOLE11;
        if (r->exam == EXAM_NO_COLOR && !depth && !whole)
            return;
        kept = r->examined && r->layout == d->layout &&
               (r->exam == EXAM_ALL_SET || (r->exam == EXAM_COLOR_SET && !depth));
        r->examined = 1;
    }
    if (r->exam == EXAM_ALL_SMALL || (r->exam == EXAM_COLOR_SMALL && !depth))
        use_scissor(r, &(VkRect2D){d->scissor.offset, {16, 16}});
    else
        use_scissor(r, &d->scissor);
    const Bound *vertices = d->vertices;
    const uint32_t *offsets = (const uint32_t *)(vertices + __builtin_popcount(v->slots));
    size_t bytes = d->offset_count * sizeof(*offsets);
    if (d->set && ((r->set != d->set && !kept) || r->layout != d->layout || memcmp(r->offsets, offsets, bytes))) {
        r->set = kept ? r->set : d->set;
        r->layout = d->layout;
        memcpy(r->offsets, offsets, bytes);
        vkCmdBindDescriptorSets(r->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, d->layout, 0, 1, &r->set,
                                d->offset_count, offsets);
    }
    use_viewport(r, d->viewport);
    for (uint32_t mask = v->slots; mask; mask &= mask - 1)
        use_vertices(r, __builtin_ctz(mask), *vertices++);
    if (d->format) {
        use_indices(r, d->indices, d->format);
        vkCmdDrawIndexed(r->cmd, d->count, d->instances, d->first, d->base, d->instance);
    } else {
        vkCmdDraw(r->cmd, d->count, d->instances, d->first, d->instance);
    }
}

static const Op11 *op11(const struct Record11 *q, uint64_t at) {
    return (const Op11 *)(q->ring + at % RING11);
}

static VkResult split_buffer11(const Gpu *g, Splits11 *s, unsigned slot) {
    VkCommandBuffer *cmd = &s->passes[slot];
    if (!*cmd) {
        VkCommandBufferAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
            .commandPool = s->pool, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1};
        CHECK(vkAllocateCommandBuffers(g->device, &alloc, cmd));
    }
    VkCommandBufferBeginInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                     .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    return vkBeginCommandBuffer(*cmd, &info);
}

static VkResult play_open11(const Gpu *g, Player11 *p, const OpenOp11 *o) {
    Recorder *r = p->out;
    p->primed = 0;
    p->splits = o->splits;
    p->mark = o->mark;
    p->trial = o->trial;
    if (o->splits) {
        uint32_t pipelines = r->pipelines;
        memset(r, 0, sizeof(*r));
        r->pipelines = pipelines;
        CHECK(split_buffer11(g, o->splits, o->slot));
        r->cmd = o->splits->passes[o->slot];
    }
    VkRenderPassBeginInfo info = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
                                  .renderPass = o->pass,
                                  .framebuffer = o->fb,
                                  .renderArea = o->area,
                                  .clearValueCount = o->clears,
                                  .pClearValues = o->values};
    if (p->trial.pool)
        vkCmdWriteTimestamp(r->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, p->trial.pool, p->trial.first);
    r->exam = o->exam;
    r->examined = 0;
    gpu_mark_begin(r->cmd, p->mark);
    vkCmdBeginRenderPass(r->cmd, &info, VK_SUBPASS_CONTENTS_INLINE);
    return VK_SUCCESS;
}

static void play_color11(const Gpu *g, Recorder *r, uint64_t at, uint64_t end, DrawPart11 part) {
    for (const Op11 *op; at != end; at += op->bytes) {
        op = op11(g->record11, at);
        if (op->kind != DRAW_OP11)
            continue;
        const DrawOp11 *d = (const DrawOp11 *)op;
        play_draw11(g, r, d, d->variant->role11 == ROLE_PRIMED ? part : DRAW_WHOLE11);
    }
}

// A pass can arrive in parts, and so can a primed run.
static VkResult play11(const Gpu *g, Player11 *p, uint64_t at, uint64_t end) {
    const struct Record11 *q = g->record11;
    Recorder *r = p->out;
    VkResult rc = VK_SUCCESS;
    for (const Op11 *op; at != end && !rc; at += op->bytes) {
        op = op11(q, at);
        switch (op->kind) {
        case SKIP11:
            break;
        case OPEN11:
            rc = play_open11(g, p, (const OpenOp11 *)op);
            break;
        case RUN11:
            p->primed = ((const RunOp11 *)op)->primed;
            p->settled = ((const RunOp11 *)op)->settled;
            p->run = at + op->bytes;
            break;
        case END_RUN11:
            if (p->primed)
                play_color11(g, r, p->run, at, p->settled ? DRAW_COLOR11 : DRAW_COLOR_STENCIL11);
            p->primed = 0;
            break;
        case DRAW_OP11: {
            const DrawOp11 *d = (const DrawOp11 *)op;
            if (!p->primed)
                play_draw11(g, r, d, DRAW_WHOLE11);
            else if (d->variant->role11 == ROLE_PRIMED)
                play_draw11(g, r, d, p->settled ? DRAW_DEPTH_STENCIL11 : DRAW_DEPTH11);
            break;
        }
        case CLEAR11: {
            const ClearOp11 *c = (const ClearOp11 *)op;
            vkCmdClearAttachments(r->cmd, 1, &c->clear, 1, &c->rect);
            break;
        }
        case STAMP11: {
            const StampOp11 *s = (const StampOp11 *)op;
            vkCmdWriteTimestamp(r->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, s->pool, s->index);
            break;
        }
        case CLOSE11:
            vkCmdEndRenderPass(r->cmd);
            gpu_mark_end(r->cmd, p->mark);
            if (p->trial.pool)
                vkCmdWriteTimestamp(r->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, p->trial.pool, p->trial.first + 1);
            if (p->splits)
                rc = vkEndCommandBuffer(r->cmd);
            break;
        }
    }
    return rc;
}

static uint64_t record_clock11(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * UINT64_C(1000000000) + ts.tv_nsec;
}

static void *record_thread11(void *arg) {
    const Gpu *g = arg;
    struct Record11 *q = g->record11;
#ifdef __linux__
    pthread_setname_np(pthread_self(), "black-record11");
    // The thread that started this one may be pinned to a core, which would
    // leave both on it.
    cpu_set_t all;
    memset(&all, 0xff, sizeof(all));
    sched_setaffinity(0, sizeof(all), &all);
#elif defined(__APPLE__)
    pthread_setname_np("black-record11");
#endif
    Player11 player = {.out = &q->recorder};
    uint64_t at = 0;
    for (;;) {
        uint64_t head = atomic_load(&q->head);
        if (head == at) {
            pthread_mutex_lock(&q->lock);
            atomic_store(&q->sleeping, 1);
            while ((head = atomic_load(&q->head)) == at && !atomic_load(&q->stop))
                pthread_cond_wait(&q->work, &q->lock);
            atomic_store(&q->sleeping, 0);
            pthread_mutex_unlock(&q->lock);
            if (head == at)
                return NULL;
        }
        uint64_t start = gpu_gap_enabled ? record_clock11() : 0;
        // After an error the batch is lost. What is left must still be consumed.
        if (!atomic_load_explicit(&q->error, memory_order_relaxed)) {
            VkResult rc = play11(g, &player, at, head);
            if (rc) {
                player.primed = 0;
                atomic_store_explicit(&q->error, rc, memory_order_relaxed);
            }
        }
        if (start)
            q->busy_ns += record_clock11() - start;
        at = head;
        atomic_store(&q->tail, player.primed ? player.run : at);
        if (atomic_load(&q->waiting)) {
            pthread_mutex_lock(&q->lock);
            pthread_cond_signal(&q->done);
            pthread_mutex_unlock(&q->lock);
        }
    }
}

static void wait_tail11(struct Record11 *q, uint64_t tail) {
    if (atomic_load_explicit(&q->tail, memory_order_acquire) >= tail)
        return;
    uint64_t start = gpu_gap_enabled ? record_clock11() : 0;
    pthread_mutex_lock(&q->lock);
    atomic_store(&q->waiting, 1);
    while (atomic_load(&q->tail) < tail)
        pthread_cond_wait(&q->done, &q->lock);
    atomic_store(&q->waiting, 0);
    pthread_mutex_unlock(&q->lock);
    if (start)
        q->wait_ns += record_clock11() - start;
}

static void send11(struct Record11 *q) {
    q->sent = q->write;
    q->unsent = 0;
    q->busy = 1;
    atomic_store(&q->head, q->sent);
    if (atomic_load(&q->sleeping)) {
        pthread_mutex_lock(&q->lock);
        pthread_cond_signal(&q->work);
        pthread_mutex_unlock(&q->lock);
    }
}

static int prepare_record11(Gpu *g) {
    if (g->record11)
        return VK_SUCCESS;
    void *memory;
    if (posix_memalign(&memory, _Alignof(struct Record11), sizeof(struct Record11)))
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    struct Record11 *q = memset(memory, 0, sizeof(*q));
    q->ring = malloc(RING11);
    if (!q->ring) {
        free(q);
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    }
    q->room = RING11;
    pthread_mutex_init(&q->lock, NULL);
    pthread_cond_init(&q->work, NULL);
    pthread_cond_init(&q->done, NULL);
    g->record11 = q;
    return VK_SUCCESS;
}

// Its buffers go later, when the GPU is done with them.
static void stop_record11(Gpu *g) {
    struct Record11 *q = g->record11;
    if (q) {
        if (q->started) {
            pthread_mutex_lock(&q->lock);
            atomic_store(&q->stop, 1);
            pthread_cond_signal(&q->work);
            pthread_mutex_unlock(&q->lock);
            pthread_join(q->thread, NULL);
        }
        pthread_mutex_destroy(&q->lock);
        pthread_cond_destroy(&q->work);
        pthread_cond_destroy(&q->done);
        free_trials11(q);
        free(q->seed);
        free(q->ring);
        free(q);
        g->record11 = NULL;
    }
}

static void fit11(struct Record11 *q, uint64_t bytes) {
    if (q->write + bytes <= q->room)
        return;
    wait_tail11(q, q->write + bytes - RING11);
    q->room = atomic_load_explicit(&q->tail, memory_order_acquire) + RING11;
}

static void wrap11(struct Record11 *q) {
    uint32_t left = RING11 - q->write % RING11;
    fit11(q, left);
    *(Op11 *)op11(q, q->write) = (Op11){SKIP11, left};
    q->write += left;
}

static void *push11(Gpu *g, unsigned kind, size_t bytes) {
    struct Record11 *q = g->record11;
    bytes = (bytes + 7) & ~(size_t)7;
    if (RING11 - q->write % RING11 < bytes)
        wrap11(q);
    fit11(q, bytes);
    Op11 *op = (Op11 *)op11(q, q->write);
    op->kind = kind;
    op->bytes = (uint32_t)bytes;
    q->write += bytes;
    return op;
}

// Gives the open pass a buffer of its own between two of the batch.
static int split11(Gpu *g) {
    struct Record11 *q = g->record11;
    Splits11 *s = &g->splits11;
    if (!q->open || s->used == SPLITS11)
        return 0;
    if (!q->started && pthread_create(&q->thread, NULL, record_thread11, g))
        return 0;
    q->started = 1;
    if (!s->pool) {
        VkCommandPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
            .queueFamilyIndex = g->adapter->family, .flags = VK_COMMAND_POOL_CREATE_TRANSIENT_BIT};
        if (vkCreateCommandPool(g->device, &pool, NULL, &s->pool))
            return 0;
    }
    VkCommandBuffer *next = &s->after[s->used];
    VkCommandBufferAllocateInfo alloc = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool = g->pool, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1};
    VkCommandBufferBeginInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                     .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    if ((!*next && vkAllocateCommandBuffers(g->device, &alloc, next)) || vkBeginCommandBuffer(*next, &info))
        return 0;
    VkResult rc = vkEndCommandBuffer(g->cmd);
    if (rc)
        g->tiles.error = rc;
    s->before[s->used] = g->cmd;
    g->cmd = *next;
    q->open->splits = s;
    q->open->slot = s->used++;
    ++q->passes;
    return 1;
}

static int enough11(const struct Record11 *q) {
    return q->unsent >= (record_mode11() == 2 ? 1 : SEND_DRAWS11);
}

// Records what was pushed, here or on the other thread. No run can be open.
static void advance11(Gpu *g) {
    struct Record11 *q = g->record11;
    int mode = record_mode11(), closing = !g->draw->pass_open11;
    int many = q->draws >= (mode == 2 ? 0 : SPLIT_DRAWS11);
    if (mode && many && !q->threaded)
        q->threaded = split11(g);
    if (q->threaded) {
        if (closing || enough11(q))
            send11(q);
    } else if (closing || !mode || many) {
        batch_recorder(g);
        forget_sets12(g);
        q->inline_player.out = &g->draw->recorder;
        VkResult rc = play11(g, &q->inline_player, q->sent, q->write);
        if (rc)
            g->tiles.error = rc;
        q->write = q->sent;
        q->unsent = 0;
        q->open = NULL;
    }
    if (closing) {
        q->open = NULL;
        q->threaded = 0;
    }
}

// Waits until every buffer of the batch is complete.
static VkResult finish_record11(Gpu *g) {
    struct Record11 *q = g->record11;
    if (g->draw) {
        g->stats.frame.pipelines += g->draw->recorder.pipelines;
        g->draw->recorder.pipelines = 0;
    }
    if (!q || !q->busy)
        return VK_SUCCESS;
    // The next batch reuses the memory at the start of the ring, still in the caches.
    if (q->write % RING11)
        wrap11(q);
    send11(q);
    wait_tail11(q, q->sent);
    q->busy = 0;
    g->stats.frame.pipelines += q->recorder.pipelines;
    q->recorder.pipelines = 0;
    if (g->stats.time) {
        g->stats.time->recorded += q->passes;
        g->stats.time->record_ns += q->busy_ns;
        g->stats.time->record_wait_ns += q->wait_ns;
    }
    q->passes = 0;
    q->busy_ns = q->wait_ns = 0;
    return (VkResult)atomic_load_explicit(&q->error, memory_order_relaxed);
}

static void clear_attachment(Gpu *g, const VkClearAttachment *clear, const VkClearRect *rect) {
    if (!g->draw || !g->draw->pass_open11) {
        vkCmdClearAttachments(g->cmd, 1, clear, 1, rect);
        return;
    }
    flush_prime11(g);
    break_seed11(g);
    ClearOp11 *op = push11(g, CLEAR11, sizeof(*op));
    op->clear = *clear;
    op->rect = *rect;
    advance11(g);
}

// Inside a pass it takes its place among the draws.
static void write_stamp11(Gpu *g, VkQueryPool pool, uint32_t index) {
    if (!g->draw || !g->draw->pass_open11) {
        vkCmdWriteTimestamp(g->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, pool, index);
        return;
    }
    flush_prime11(g);
    StampOp11 *op = push11(g, STAMP11, sizeof(*op));
    op->pool = pool;
    op->index = index;
    advance11(g);
}

// Whole-attachment clears that arrived before the first draw are load operations.
static int open_pass11(Gpu *g) {
    if (!g->draw || !g->draw->opening.waiting)
        return VK_SUCCESS;
    Opening11 *o = &g->draw->opening;
    o->waiting = 0;
    CHECK(prepare_record11(g));
    VkRenderPass loaded = VK_NULL_HANDLE;
    int seeds = open_seed11(g, o);
    if (seeds)
        CHECK(legacy_clear_pass(g, &o->layout, o->mask & ~DEPTH_CLEAR, &loaded));
    if (o->mask || o->layout.depth_layout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL)
        CHECK(legacy_clear_pass(g, &o->layout, o->mask, &o->pass));
    TrialMark11 trial = {0};
    if (!seeds)
        CHECK(begin_trial11(g, o->fb, &trial));
    OpenOp11 *op = push11(g, OPEN11, sizeof(*op));
    op->splits = NULL;
    op->slot = 0;
    op->mark = open_draw_pass(&g->stats, g->draw->area.extent, o->views, o->colors, o->depth, o->pass);
    op->exam = g->stats.time ? gpu_draws_open.exam : EXAM_NONE;
    op->trial = trial;
    op->pass = o->pass;
    op->fb = o->fb;
    op->area = g->draw->area;
    op->clears = o->mask ? o->attachments : 0;
    memcpy(op->values, o->values, sizeof(op->values));
    struct Record11 *q = g->record11;
    q->open = op;
    q->pass = o->fb;
    q->draws = q->runs = 0;
    g->draw->pass_open11 = 1;
    if (seeds) {
        q->threaded = split11(g);
        // Hidden pixels are gone already. Its own depth does not have to go first.
        q->first_pays = !q->threaded;
        if (q->threaded) {
            op->pass = loaded;
            load_seed11(q, op->slot);
        }
    }
    return VK_SUCCESS;
}

static int close_pass11(Gpu *g) {
    if (!g->draw->pass_open11)
        return 0;
    flush_prime11(g);
    close_seed11(g);
    push11(g, CLOSE11, sizeof(Op11));
    gpu_pass_close(&g->stats);
    g->draw->pass_open11 = 0;
    advance11(g);
    return 1;
}
