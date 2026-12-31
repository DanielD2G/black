#pragma once
#include <pthread.h>
#include <stdatomic.h>
#ifdef __linux__
#include <sched.h>
#endif
#include "ways11.h"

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
    int begun; // The first one goes before the depth that the pass starts from.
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
    VkPipeline untiled; // Drawn last, see untiled12.h.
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
    VkPipeline untiled;
    int primed, settled; // Inside a primed run. Only the depth is there, and maybe the stencil,
    uint64_t run; // and the color starts again from here.
} Player11;

static void flush_prime11(Gpu *g);
static int open_seed11(Gpu *g, const Opening11 *o);
static int seed_mode11(void);
static void load_seed11(struct Record11 *q, OpenOp11 *op);
static void break_seed11(Gpu *g);
static void close_seed11(Gpu *g);
static void rest_seed11(struct Record11 *q);
static TrialMark11 begin_trial11(Gpu *g, int seeds);
static void end_trial11(Gpu *g);
static VkPipeline untiled_pass12(Gpu *g, const TileLayout *targets, VkRenderPass pass);
static void free_clocks11(Gpu *g);

// What the last pass with a name did with its depth, see settle_open11.
enum { DEPTH_HABITS11 = 256 };
typedef struct {
    PassKey11 pass;
    int idle, barred;
} DepthHabit11;

struct Record11 {
    uint8_t *ring;
    // Positions grow forever. The draw thread writes up to `write` and has
    // given away what comes before `sent`.
    uint64_t write, sent, room;
    // Inline playback rewinds write, but cannot restore overwritten draws.
    uint64_t overwritten;
    OpenOp11 *open; // Until part of the pass is recorded.
    unsigned draws, unsent;
    int threaded, busy;
    // The depth of the open pass, see settle_open11. `fresh` until its begin is
    // sent, and `idle` once it left without a load or a store of its depth.
    int fresh, idle;
    unsigned uses;
    DepthHabit11 habits[DEPTH_HABITS11], *habit; // The one of the open pass, if it can be idle.
    PassKey11 pass;
    Pass11 *known;       // What is remembered of the open pass, if something is.
    unsigned runs;       // Its long ones.
    // How it is to be drawn, how it was, and the ways that it could have taken.
    unsigned way, drawn, offers;
    unsigned part; // What its time is for, see trial11.h, or zero.
    int clock;
    Passes11 memory;
    struct Clocks11 *clocks;
    struct Seed11 *seed;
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
#ifdef __APPLE__
        // After a draw without a stencil test, MoltenVK drops a reference equal to the one of an
        // earlier pass or clear, although Metal has forgotten it. Another one in between is enough.
        if (changed)
            vkCmdSetStencilReference(r->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, (masks_ref >> 16) ^ 1);
#endif
        if (diff & 0xff0000)
            vkCmdSetStencilReference(r->cmd, VK_STENCIL_FACE_FRONT_AND_BACK, masks_ref >> 16);
        r->stencil_masks_ref = masks_ref;
    }
    if (g->tiles.cull && !r->static_cull) {
        if (changed || r->cull != cull)
            set_cull12(g->tiles.cull, r->cmd, r->cull = cull);
        if (changed || r->ccw != ccw) {
            r->ccw = ccw;
            set_front12(g->tiles.front, r->cmd, ccw ? VK_FRONT_FACE_COUNTER_CLOCKWISE : VK_FRONT_FACE_CLOCKWISE);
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
    p->untiled = o->untiled;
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
    if (p->trial.pool && !p->trial.begun)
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

// Its fixed state takes the place of what the last draw had set.
static void play_untiled11(Recorder *r, VkPipeline pipeline) {
    vkCmdBindPipeline(r->cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
    vkCmdDraw(r->cmd, 1, 0, 0, 0);
    *r = (Recorder){.cmd = r->cmd, .batch = r->batch, .static_cull = r->static_cull, .pipelines = r->pipelines};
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
            if (p->untiled)
                play_untiled11(r, p->untiled);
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

// What a draw does to the depth and the stencil. One that always passes and
// writes neither does nothing.
enum { DEPTH_READS11 = 1, DEPTH_WRITES11 = 2 };

static unsigned depth_uses11(const Variant *v) {
    const uint32_t test = v->depth & 15;
    return ((test > 1 && test != 9) || v->stencil ? DEPTH_READS11 : 0) |
           (v->depth & 16 || v->stencil & 0x1ff1ff ? DEPTH_WRITES11 : 0);
}

static int pass_idle11(const Gpu *g) {
    return g->draw->pass_open11 && g->record11->idle;
}

// Its begin can still change, and no draw has used the depth.
static int pass_fresh11(const Gpu *g) {
    return g->draw->pass_open11 && g->record11->fresh && !g->record11->uses;
}

// Chooses the load and the store of the depth when the begin of a pass is about
// to be recorded. By then a short pass is complete. Games keep a depth bound,
// and clear it, while they draw a whole screen of sprites that never use it,
// and a tiler would read it from memory and write it back for nothing. A clear
// that the pass does not need goes on waiting. When draws are still to come,
// the pass does as the last one with its name did, and ends if that was wrong.
// BLACK_IDLE_DEPTH11=0 always loads and stores.
static void settle_open11(Gpu *g, int closing) {
    struct Record11 *q = g->record11;
    if (!q->fresh)
        return;
    q->fresh = 0;
    Opening11 *o = &g->draw->opening;
    OpenOp11 *op = q->open;
    const unsigned clears = o->mask & (DEPTH_CLEAR | STENCIL_CLEAR);
    unsigned mask = o->mask;
    if (!q->uses && (closing || (q->habit->idle && !q->habit->barred))) {
        const VkImageAspectFlags aspects = (clears & DEPTH_CLEAR ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) |
                                           (clears & STENCIL_CLEAR ? VK_IMAGE_ASPECT_STENCIL_BIT : 0);
        if (!clears || queue_depth11(g, o->depth_id, o->face, aspects, o->values[o->attachments - 1].depthStencil)) {
            mask = (mask & ~clears) | IDLE_DEPTH11;
            q->idle = 1;
        }
    } else if (closing && !(q->uses & DEPTH_WRITES11) && !clears) {
        mask |= KEPT_DEPTH11;
    }
    memcpy(op->values, o->values, sizeof(op->values));
    op->clears = mask & ~(IDLE_DEPTH11 | KEPT_DEPTH11) ? o->attachments : 0;
    if (mask == o->mask && !(mask & (DEPTH_CLEAR | STENCIL_CLEAR)))
        return;
    VkRenderPass pass;
    VkResult rc = legacy_clear_pass(g, &o->layout, mask, &pass);
    if (rc) {
        g->tiles.error = rc;
        return;
    }
    amend_draw_pass(&g->stats, op->pass, pass);
    op->pass = pass;
}

// A draw needs the depth that the open pass did without.
static void break_idle11(Gpu *g) {
    g->record11->habit->barred = 1;
    leave_draw11(g);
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

// The GPU is done with everything. Its buffers go with their pools.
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
        free_clocks11(g);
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
    VkCommandBufferBeginInfo info = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                                     .flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
    if ((!*next && batch_buffer12(g, VK_COMMAND_BUFFER_LEVEL_PRIMARY, next)) || vkBeginCommandBuffer(*next, &info))
        return 0;
    // Keep the buffer on the game thread until the pass is complete.
    // Finish its pending barriers now. A later draw can still need a
    // transition of an unrelated depth image before the entire pass.
    forget_pending(&pending_barrier, g->cmd);
    s->before[s->used] = g->cmd;
    g->cmd = *next;
    q->open->splits = s;
    q->open->slot = s->used++;
    ++q->passes;
    return 1;
}

static VkCommandBuffer before_depth_read11(Gpu *g, uint32_t id) {
    const struct Record11 *q = g->record11;
    if (!g->draw || !g->draw->pass_open11 || g->tiles.pending ||
        g->depth_id11 == id || g->draw->opening.depth_id == id || q->pass.seeded)
        return VK_NULL_HANDLE;
    // A short inline pass has no insertion point once play11 has begun.
    if (!q->threaded)
        return q->open ? g->cmd : VK_NULL_HANDLE;
    const Splits11 *s = &g->splits11;
    return s->used > s->submitted ? s->before[s->used - 1] : VK_NULL_HANDLE;
}

static int enough11(const struct Record11 *q) {
    return q->unsent >= (record_mode11() == 2 ? 1 : SEND_DRAWS11);
}

// Records what was pushed, here or on the other thread. No run can be open.
static void advance11(Gpu *g) {
    struct Record11 *q = g->record11;
    int mode = record_mode11(), closing = !g->draw->pass_open11;
    int many = q->draws >= (mode == 2 ? 0 : SPLIT_DRAWS11);
    // Clears and timestamps take space without counting as draws. Publish or
    // play them before fit11 could wait for a tail beyond what we sent. Leave
    // the rest of the ring available for the next uninterrupted run.
    int full = q->write - q->sent >= RING11 / 4;
    if (mode && many && !q->threaded)
        q->threaded = split11(g);
    if (q->threaded) {
        if (closing || full || enough11(q)) {
            settle_open11(g, closing);
            send11(q);
        }
    } else if (closing || full || !mode || many) {
        settle_open11(g, closing);
        batch_recorder(g);
        forget_sets12(g);
        q->inline_player.out = &g->draw->recorder;
        VkResult rc = play11(g, &q->inline_player, q->sent, q->write);
        if (rc)
            g->tiles.error = rc;
        if (q->write > RING11 && q->write - RING11 > q->overwritten)
            q->overwritten = q->write - RING11;
        q->write = q->sent;
        q->unsent = 0;
        q->open = NULL;
    }
    if (closing) {
        if (q->threaded) {
            Splits11 *s = &g->splits11;
            VkResult rc = vkEndCommandBuffer(s->before[s->used - 1]);
            if (rc)
                g->tiles.error = rc;
        }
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
    if (clear->aspectMask & (VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT))
        g->record11->uses |= DEPTH_WRITES11;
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

// A new name takes the place of an older one.
static DepthHabit11 *depth_habit11(struct Record11 *q) {
    const PassKey11 name = short_name11(q->pass);
    DepthHabit11 *h = &q->habits[mix_pass11(name.fb, (uint64_t)name.clears << 32 | name.nth) % DEPTH_HABITS11];
    if (memcmp(&h->pass, &name, sizeof(name)))
        *h = (DepthHabit11){.pass = name};
    return h;
}

// Whole-attachment clears that arrived before the first draw are load operations.
static int open_pass11(Gpu *g) {
    if (!g->draw || !g->draw->opening.waiting)
        return VK_SUCCESS;
    Opening11 *o = &g->draw->opening;
    o->waiting = 0;
    CHECK(prepare_record11(g));
    struct Record11 *q = g->record11;
    q->pass = name_pass11(&q->memory, g->batch, o->fb, o->mask, 0);
    VkRenderPass loaded = VK_NULL_HANDLE;
    int seeds = open_seed11(g, o);
    if (seeds)
        CHECK(legacy_clear_pass(g, &o->layout, o->mask & ~DEPTH_CLEAR, &loaded));
    if (o->mask || o->layout.depth_layout == VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL)
        CHECK(legacy_clear_pass(g, &o->layout, o->mask, &o->pass));
    q->pass.seeded = seeds != 0;
    q->known = find_pass11(&q->memory, &q->pass, g->batch);
    q->offers = seeds && seed_mode11() == 1 ? SEEDED11 : 0;
    const TrialMark11 trial = begin_trial11(g, seeds);
    OpenOp11 *op = push11(g, OPEN11, sizeof(*op));
    op->splits = NULL;
    op->slot = 0;
    op->mark = open_draw_pass(&g->stats, g->draw->area.extent, o->views, o->colors, o->depth, o->pass);
    pass_formats(g, &o->layout);
    op->exam = g->stats.time ? gpu_draws_open.exam : EXAM_NONE;
    op->trial = trial;
    op->pass = o->pass;
    op->untiled = q->way & UNTILED11 ? untiled_pass12(g, &o->layout, o->pass) : VK_NULL_HANDLE;
    q->drawn = op->untiled ? UNTILED11 : 0;
    op->fb = o->fb;
    op->area = g->draw->area;
    op->clears = o->mask ? o->attachments : 0;
    memcpy(op->values, o->values, sizeof(op->values));
    q->open = op;
    q->draws = q->runs = 0;
    q->uses = 0;
    q->idle = 0;
    q->fresh = g->tiles.idle_depth11 && o->depth && !seeds;
    q->habit = q->fresh ? depth_habit11(q) : NULL;
    g->draw->pass_open11 = 1;
    if (q->way & SEEDED11) {
        q->threaded = split11(g);
        if (q->threaded) {
            op->pass = loaded;
            load_seed11(q, op);
            q->drawn |= SEEDED11;
        } else {
            q->way |= DEPTH_FIRST11;
        }
    } else if (seeds && !q->known->choice.part) {
        rest_seed11(q);
    }
    return VK_SUCCESS;
}

static int close_pass11(Gpu *g) {
    if (!g->draw->pass_open11)
        return 0;
    flush_prime11(g);
    close_seed11(g);
    end_trial11(g);
    push11(g, CLOSE11, sizeof(Op11));
    g->draw->pass_open11 = 0;
    advance11(g);
    struct Record11 *q = g->record11;
    gpu_draws_open.prime.asked = q->way;
    gpu_draws_open.prime.way = q->drawn;
    gpu_pass_close(&g->stats);
    if (q->habit)
        q->habit->idle = !q->uses;
    return 1;
}
