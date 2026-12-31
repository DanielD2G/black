// The device has one outstanding batch, except for a D3D11 Flush immediately
// followed by Present. That pair shares a completion fence but needs two pools.
// Keep the query memory and logging bounded even for apps that never Present.
enum { GPU_PASSES = 512, GPU_QUERIES = 2 + 2 * GPU_PASSES, GPU_VIEWS = 9 * GPU_PASSES, GPU_OPS = 1024,
       GPU_COUNTERS = 5 };

typedef struct {
    VkQueryPool pool, shaded, ops;
    unsigned first, count, op_count, missed_marks;
    int64_t begin, submit; // CLOCK_MONOTONIC on the recording thread
    SubmitTime12 call;
    int release;    // copy of the display fence this batch waits for, or -1
} GpuBatch;

// One dispatch, copy or clear between passes. Its time also covers the
// barriers before it, up to the end of the previous operation. An operation
// chosen by BLACK_GPU_OPS has two more marks: a nameless one where its time
// starts and "barrier", so that waiting is not taken for its own work.
typedef struct {
    const char *kind;
    uint32_t size[3], pso;
    unsigned pass;
    int waits; // a barrier separates it from the previous one
    uint64_t ns;
} GpuOp;

// BLACK_GPU_FRAGMENTS=1 also counts the vertices and fragments that the device
// shades in each pass, and the triangles before and after clipping. It is
// apart because the counter may cost time and secondaries cannot inherit it.
static int gpu_fragments(void) {
    static int on = -1;
    if (on < 0) {
        const char *flag = getenv("BLACK_GPU_FRAGMENTS");
        on = flag && !strcmp(flag, "1");
    }
    return on;
}

// Work recorded outside render passes, attributed to the gap before the next
// pass (or to the tail of its batch). Stage and layout masks are unions.
typedef struct {
    uint32_t barriers, all, images, layouts, src, dst, copies, dispatches, clears;
} GpuGap;

// One instant in GPU ticks and in CLOCK_MONOTONIC, zero while unknown.
static uint64_t gpu_clocks[2];
// Completion of the previous batch in GPU ticks. Batches retire in order.
static uint64_t gpu_last_end;

// BLACK_GPU_EXAM=1 asks what the draws of a D3D11 pass spend their time on by
// leaving some of the work out, one way after another for some frames each. The
// image is wrong meanwhile, so it is only for measuring.
enum { EXAM_NONE, EXAM_COLOR_SMALL, EXAM_ALL_SMALL, EXAM_COLOR_SET, EXAM_ALL_SET, EXAM_NO_COLOR, EXAMS, EXAM_FRAMES = 40 };

static uint32_t gpu_exam(uint64_t frame) {
    static int on = -1;
    if (on < 0) {
        const char *flag = getenv("BLACK_GPU_EXAM");
        on = flag && !strcmp(flag, "1");
    }
    return on ? frame / EXAM_FRAMES % EXAMS : EXAM_NONE;
}

static int gpu_gap_enabled;
// First four bytes of the D3D12 PSO digest or the D3D11 program ID, for diagnostics.
static uint32_t gpu_pso_bound;
static GpuGap gpu_gap_open;

// D3D11 draws that could lay down their depth first, see prime11.h. A draw
// that cannot is counted under each of its reasons.
#define PRIME_REASONS(X)                                                                            \
    X(NO_TEST, no_test) X(READ_ONLY, read_only) X(FIRST_WINS, first_wins) X(COMPARE, compare)       \
    X(STENCIL_OP, stencil_op) X(STENCIL_TEST, stencil_test) X(BLEND, blend) X(NO_COLOR, no_color)   \
    X(SAMPLES, samples) X(UAV, uav) X(SV_DEPTH, sv_depth) X(DISCARD_GRADIENT, discard_gradient)     \
    X(DISCARD_OTHER, discard_other) X(INSTANCES, instances)
#define PRIME_ENUM(id, name) PRIME_##id,
enum { PRIME_REASONS(PRIME_ENUM) PRIME_REASON_COUNT };

typedef struct {
    uint32_t draws, eligible, held, runs, primed, settled, bare, discard, cost_max, why[PRIME_REASON_COUNT];
    uint64_t vertices, cost, eligible_cost, first_cost;
    // What the draws with stencil ask for, and changes from one of them to the next.
    uint32_t stencil, stencil_func, stencil_fail, stencil_zfail, stencil_pass, stencil_replace;
    uint32_t stencil_masks, stencil_ref, stencil_ops, masks_ref;
    // Runs that ended because of the next draw.
    uint32_t cut_alone, cut_color, cut_stencil, cut_order;
    // Draws of an earlier pass, how many this one repeats, and what it did about it, see seed11.h.
    uint32_t seed_draws, seed_found, seed_holes, seeded;
    uint32_t asked, way; // How the pass was to be drawn and how it was, see trial11.h.
} GpuPrime;

// Draws recorded inside the open pass. Depth counts draws that test or
// write depth, or use stencil.
typedef struct {
    uint32_t draws, depth, equal, writes, fast, pso_first, pso_last, psos;
    uint64_t vertices;
    // D3D11: draws that change the pipeline or the descriptor set, how many
    // descriptors of the new set differ from the last one, by what they are,
    // how many images it has, and draws where even the offsets are the same.
    struct { uint32_t pipelines, sets, images, samplers, buffers, slots, twins; } change;
    GpuPrime prime;
    uint32_t exam; // See gpu_exam.
    uint32_t repeats, repeats_first; // See count_repeats11.
    uint32_t early_depth; // Independent depth transitions moved before this pass.
    uint32_t faded; // Draws left out before this pass, or inside of it, see faded11.h.
} GpuDraws;

static GpuDraws gpu_draws_open;

typedef struct {
    AttachmentOps ops;
    VkExtent2D area;
    unsigned submit, target, reopens, valid;
    uint64_t ns, gap_ns, work[GPU_COUNTERS];
    GpuGap gap;
    GpuDraws draws;
    unsigned colors;
    VkFormat formats[8], depth;
    uint16_t view_ids[9]; // Per-frame IDs. The final entry is the depth view.
    VkImageLayout depth_layout;
    const char *ended_by;
} GpuPass;

#include "black_profiler.h"
typedef struct GpuTime {
    GpuStats *owner;
    VkDevice device;
    uint64_t mask, frame, ns, tail_ns;
    double period;
    PFN_vkGetCalibratedTimestampsEXT calibrate;
    GpuGap tail;
    GpuBatch batches[2];
    unsigned active, count, views, reopens, invalid, published, report_every, timing_ops;
    FrameStats totals;
    VkImageView targets[GPU_VIEWS];
    GpuPass passes[GPU_PASSES];
    GpuOp ops[2][GPU_OPS];
    uint64_t ticks[GPU_QUERIES], shaded[GPU_PASSES][GPU_COUNTERS], op_ticks[GPU_OPS];
    // Passes that the recording thread of record11.h took, the time that it
    // worked and the time that the draw thread waited for it.
    unsigned recorded;
    uint64_t record_ns, record_wait_ns;
} GpuTime;

// Of the batch being recorded. Devices and deferred batches own one each.
static GpuTime *gpu_ops_time;

// BLACK_GPU_OPS chooses the operations to mark, since each mark waits for the
// caches and some hundreds of them make a frame milliseconds longer: 0 is none,
// HEX,HEX... the dispatches of the PSOs whose digest starts with one of those
// eight digits, "compute" all dispatches, "copies" anything else. "passes"
// brackets every operation only on frames selected by BLACK_GPU_PASSES.
// Unset or 1 marks all of them without individual starting marks.
enum { GPU_OPS_NONE, GPU_OPS_LIST, GPU_OPS_ALL };

static int gpu_ops_mode(const char *list) {
    return !list || !*list || !strcmp(list, "1") ? GPU_OPS_ALL : strcmp(list, "0") ? GPU_OPS_LIST : GPU_OPS_NONE;
}

static int gpu_op_listed(const char *list, const char *kind, uint32_t pso) {
    if (!strcmp(list, "all") || !strcmp(list, "passes"))
        return 1;
    if (strcmp(kind, "dispatch") && strcmp(kind, "indirect"))
        return strstr(list, "copies") != NULL;
    if (!strcmp(list, "compute"))
        return 1;
    char name[9];
    snprintf(name, sizeof(name), "%08x", pso);
    return strstr(list, name) != NULL;
}

// For tests: how BLACK_GPU_OPS=list treats an operation.
int black_test_gpu_op(const char *list, const char *kind, uint32_t pso) {
    const int mode = gpu_ops_mode(list);
    return mode == GPU_OPS_LIST ? gpu_op_listed(list, kind, pso) * GPU_OPS_LIST : mode;
}

static const char *gpu_ops_list(void) {
    static const char *list;
    if (!list && !(list = getenv("BLACK_GPU_OPS")))
        list = "";
    return list;
}

static int gpu_ops_enabled(const GpuTime *t) {
    const char *list = gpu_ops_list();
    return strcmp(list, "passes") ? gpu_ops_mode(list) != GPU_OPS_NONE
                                  : t && t->report_every && (t->frame + 1) % t->report_every == 0;
}

static int gpu_op_chosen(const char *kind) {
    static int mode = -1;
    if (mode < 0)
        mode = gpu_ops_mode(gpu_ops_list());
    if (mode != GPU_OPS_LIST)
        return mode;
    return gpu_ops_time && gpu_ops_time->timing_ops && gpu_op_listed(gpu_ops_list(), kind, gpu_pso_bound)
        ? GPU_OPS_LIST : GPU_OPS_NONE;
}

static void gpu_op_mark(VkCommandBuffer cmd, const char *kind, uint32_t x, uint32_t y, uint32_t z) {
    GpuTime *t = gpu_ops_time;
    if (!t || !t->mask || !t->active)
        return;
    unsigned at = t->active - 1;
    GpuBatch *b = &t->batches[at];
    if (!b->ops || b->op_count == GPU_OPS) {
        ++b->missed_marks;
        return;
    }
    static uint32_t barriers;
    t->ops[at][b->op_count] = (GpuOp){.kind = kind, .size = {x, y, z}, .pso = gpu_pso_bound,
                                      .pass = t->count + 1, .waits = barriers != gpu_gap_open.barriers};
    barriers = gpu_gap_open.barriers;
    vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, b->ops, b->op_count++);
}

static void gpu_op(VkCommandBuffer cmd, const char *kind, uint32_t x, uint32_t y, uint32_t z) {
    if (gpu_op_chosen(kind))
        gpu_op_mark(cmd, kind, x, y, z);
}

static int gpu_time_requested(void) {
    const char *flag = getenv("BLACK_GPU_STATS");
    return flag && !strcmp(flag, "1");
}

static int64_t gpu_clock_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * INT64_C(1000000000) + ts.tv_nsec;
}

// Keep batch totals even when sampling the much larger per-pass reports.
static unsigned gpu_pass_period(const char *flag) {
    if (!flag || *flag < '0' || *flag > '9')
        return 1;
    char *end;
    unsigned long value = strtoul(flag, &end, 10);
    return !*end && value <= UINT32_MAX ? (unsigned)value : 1;
}

unsigned black_test_gpu_pass_period(const char *flag) { return gpu_pass_period(flag); }

static void gpu_time_init(GpuStats *s, VkDevice device, uint64_t mask, float period, int calibrated) {
    if (!gpu_time_requested())
        return;
    GpuTime *t = s->time = calloc(1, sizeof(*t));
    if (!t) {
        fprintf(stderr, "compat gpu_clock unavailable=1\n");
        return;
    }
    t->owner = s;
    t->device = device;
    t->mask = mask;
    t->period = period;
    t->report_every = gpu_pass_period(getenv("BLACK_GPU_PASSES"));
    if (calibrated)
        t->calibrate = (PFN_vkGetCalibratedTimestampsEXT)
            vkGetDeviceProcAddr(device, "vkGetCalibratedTimestampsEXT");
    gpu_gap_enabled = 1;
    gpu_ops_time = t;
    fprintf(stderr, "compat gpu_clock bits=%u period_ns=%.9g max_passes=%d\n",
            (unsigned)__builtin_popcountll(mask), period, GPU_PASSES);
}

static void gpu_time_free(GpuTime *t) {
    if (!t)
        return;
    if (gpu_ops_time == t)
        gpu_ops_time = NULL;
    for (unsigned i = 0; i < 2; ++i) {
        vkDestroyQueryPool(t->device, t->batches[i].ops, NULL);
        vkDestroyQueryPool(t->device, t->batches[i].pool, NULL);
        vkDestroyQueryPool(t->device, t->batches[i].shaded, NULL);
    }
    free(t);
}

static void gpu_batch_begin(GpuTime *t, VkCommandBuffer cmd) {
    gpu_ops_time = t;
    GpuBatch *b = &t->batches[t->active++];
    b->first = t->count;
    b->count = b->op_count = b->missed_marks = 0;
    b->begin = gpu_clock_ns();
    b->submit = 0;
    b->call = (SubmitTime12){0};
    b->release = -1;
    gpu_gap_open = (GpuGap){0};
    if (!t->mask)
        return;
    if (!b->pool) {
        VkQueryPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
            .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = GPU_QUERIES};
        VkQueryPool pool;
        VkResult rc = vkCreateQueryPool(t->device, &info, NULL, &pool);
        if (rc) {
            fprintf(stderr, "compat gpu_clock pool_error=%d\n", rc);
            t->mask = 0;
            return;
        }
        b->pool = pool;
    }
    t->timing_ops = gpu_ops_enabled(t);
    if (t->timing_ops && !b->ops) {
        VkQueryPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
            .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = GPU_OPS};
        if (vkCreateQueryPool(t->device, &info, NULL, &b->ops))
            b->ops = VK_NULL_HANDLE;
    }
    if (t->timing_ops && b->ops)
        vkCmdResetQueryPool(cmd, b->ops, 0, GPU_OPS);
    if (gpu_fragments() && !b->shaded) {
        VkQueryPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
            .queryType = VK_QUERY_TYPE_PIPELINE_STATISTICS, .queryCount = GPU_PASSES,
            .pipelineStatistics = VK_QUERY_PIPELINE_STATISTIC_INPUT_ASSEMBLY_VERTICES_BIT |
                VK_QUERY_PIPELINE_STATISTIC_INPUT_ASSEMBLY_PRIMITIVES_BIT |
                VK_QUERY_PIPELINE_STATISTIC_VERTEX_SHADER_INVOCATIONS_BIT |
                VK_QUERY_PIPELINE_STATISTIC_CLIPPING_PRIMITIVES_BIT |
                VK_QUERY_PIPELINE_STATISTIC_FRAGMENT_SHADER_INVOCATIONS_BIT};
        if (vkCreateQueryPool(t->device, &info, NULL, &b->shaded))
            b->shaded = VK_NULL_HANDLE;
    }
    if (b->shaded)
        vkCmdResetQueryPool(cmd, b->shaded, 0, GPU_PASSES);
    vkCmdResetQueryPool(cmd, b->pool, 0, GPU_QUERIES);
    vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, b->pool, 0);
}

static inline void gpu_batch_end(GpuTime *t, VkCommandBuffer cmd) {
    if (t) {
        GpuGap *g = &t->tail, *o = &gpu_gap_open;
        g->barriers += o->barriers, g->all += o->all, g->images += o->images, g->layouts |= o->layouts;
        g->src |= o->src, g->dst |= o->dst, g->copies += o->copies, g->dispatches += o->dispatches;
        g->clears += o->clears;
        *o = (GpuGap){0};
    }
    if (t && t->mask)
        vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, t->batches[t->active - 1].pool, 1);
}

// The queries around one pass. Whoever records the pass writes them, which can
// be a thread that never touches the rest of these statistics.
typedef struct {
    VkQueryPool pool, shaded;
    unsigned pass; // From 1. Zero measures nothing.
} GpuMark;

static inline void gpu_mark_begin(VkCommandBuffer cmd, GpuMark m) {
    // Same stage at both pass boundaries measures the difference between
    // completion markers without inserting a barrier to serialize draws.
    if (m.pool)
        vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, m.pool, 2 * m.pass);
    if (m.shaded)
        vkCmdBeginQuery(cmd, m.shaded, m.pass - 1, 0);
}

static inline void gpu_mark_end(VkCommandBuffer cmd, GpuMark m) {
    if (m.shaded)
        vkCmdEndQuery(cmd, m.shaded, m.pass - 1);
    if (m.pool)
        vkCmdWriteTimestamp(cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, m.pool, 2 * m.pass + 1);
}

// IDs are local to a frame. Count each bound color/depth view once, including
// MRT slots, irrespective of which framebuffer, load op or pipeline used it.
static GpuMark gpu_pass_open(GpuStats *s, VkExtent2D area, const VkImageView *colors, unsigned n,
                             VkImageView depth, AttachmentOps ops) {
    if (!s->enabled && !s->time)
        return (GpuMark){0};
    FrameStats *f = &s->frame;
    ++f->passes;
    f->ops.loads += ops.loads;
    f->ops.clears += ops.clears;
    f->ops.dont_care += ops.dont_care;
    f->ops.stores += ops.stores;
    f->ops.resolves += ops.resolves;
    GpuTime *t = s->time;
    if (!t || t->count >= GPU_PASSES)
        return (GpuMark){0};
    GpuBatch *b = &t->batches[t->active - 1];
    GpuPass *p = &t->passes[t->count++];
    *p = (GpuPass){.ops = ops, .area = area, .submit = f->submits + 1, .gap = gpu_gap_open};
    gpu_gap_open = (GpuGap){0};
    gpu_draws_open = (GpuDraws){.exam = gpu_exam(t->frame), .faded = gpu_draws_open.faded};
    for (unsigned i = 0; i <= n; ++i) {
        VkImageView view = i < n ? colors[i] : depth;
        if (!view)
            continue;
        unsigned j = 0;
        while (j < t->views && t->targets[j] != view)
            ++j;
        if (j == t->views)
            t->targets[t->views++] = view;
        else
            ++p->reopens;
        if (!p->target)
            p->target = j + 1;
        p->view_ids[i < n ? i : 8] = (uint16_t)(j + 1);
    }
    t->reopens += p->reopens;
    ++b->count;
    return t->mask ? (GpuMark){b->pool, b->shaded, b->count} : (GpuMark){0};
}

static inline GpuMark gpu_pass_close(GpuStats *s) {
    GpuTime *t = s->time;
    if (!t || !t->count || s->frame.passes > GPU_PASSES)
        return (GpuMark){0};
    t->passes[t->count - 1].draws = gpu_draws_open;
    gpu_draws_open.faded = 0;
    const GpuBatch *b = &t->batches[t->active - 1];
    return t->mask ? (GpuMark){b->pool, b->shaded, b->count} : (GpuMark){0};
}

static inline void gpu_pass_begin(GpuStats *s, VkCommandBuffer cmd, VkExtent2D area,
                                  const VkImageView *colors, unsigned n, VkImageView depth, AttachmentOps ops) {
    gpu_mark_begin(cmd, gpu_pass_open(s, area, colors, n, depth, ops));
}

static inline void gpu_pass_end(GpuStats *s, VkCommandBuffer cmd) {
    gpu_mark_end(cmd, gpu_pass_close(s));
}

static inline uint64_t gpu_elapsed(const GpuTime *t, const uint64_t *ticks) {
    return (uint64_t)(((ticks[1] - ticks[0]) & t->mask) * t->period + 0.5);
}

// One frame reports some hundred lines. Written one by one they took a tenth
// of the submitting thread, so gather them and write once.
static _Thread_local struct {
    char text[1 << 15];
    size_t used;
} gpu_said;

static void gpu_say_all(void) {
    if (gpu_said.used)
        fwrite(gpu_said.text, 1, gpu_said.used, stderr);
    gpu_said.used = 0;
}

__attribute__((format(printf, 1, 2))) static void gpu_say(const char *format, ...) {
    for (int retry = 0; retry < 2; ++retry) {
        size_t left = sizeof(gpu_said.text) - gpu_said.used;
        va_list args;
        va_start(args, format);
        int length = vsnprintf(gpu_said.text + gpu_said.used, left, format, args);
        va_end(args);
        if (length >= 0 && (size_t)length < left) {
            gpu_said.used += (size_t)length;
            return;
        }
        gpu_say_all();
    }
}

static void gpu_prime_report(uint64_t frame, unsigned pass, const GpuPrime *c) {
#define PRIME_NAME(id, name) #name,
    static const char *const names[] = {PRIME_REASONS(PRIME_NAME)};
    gpu_say("compat gpu_prime frame=%llu pass=%u draws=%u eligible=%u held=%u runs=%u primed=%u settled=%u bare=%u eligible_vertices=%llu "
            "eligible_cost=%llu first_cost=%llu cost=%llu cost_max=%u discard=%u",
            (unsigned long long)frame, pass, c->draws, c->eligible, c->held, c->runs, c->primed, c->settled, c->bare,
            (unsigned long long)c->vertices,
            (unsigned long long)c->eligible_cost, (unsigned long long)c->first_cost,
            (unsigned long long)c->cost, c->cost_max, c->discard);
    for (unsigned i = 0; i < PRIME_REASON_COUNT; ++i)
        gpu_say(" %s=%u", names[i], c->why[i]);
    gpu_say(" cut_alone=%u cut_color=%u cut_stencil=%u cut_order=%u seed_draws=%u seed_found=%u seed_holes=%u seeded=%u asked=%u way=%u\n", c->cut_alone, c->cut_color,
            c->cut_stencil, c->cut_order, c->seed_draws, c->seed_found, c->seed_holes, c->seeded, c->asked, c->way);
    if (c->stencil)
        gpu_say("compat gpu_prime_stencil frame=%llu pass=%u draws=%u func=%u fail=%u zfail=%u pass_op=%u "
                "replace=%u mask_changes=%u ref_changes=%u last_ops=%07x last_read=%02x last_write=%02x last_ref=%02x\n",
                (unsigned long long)frame, pass, c->stencil, c->stencil_func, c->stencil_fail, c->stencil_zfail,
                c->stencil_pass, c->stencil_replace, c->stencil_masks, c->stencil_ref, c->stencil_ops,
                c->masks_ref & 255, (c->masks_ref >> 8) & 255, c->masks_ref >> 16);
}

// Publish may precede or follow the last fence. Never turn a missing timestamp
// into a valid zero, or include CPU gaps between independent submissions.
// Load operations of extensions are large numbers, not the next entries of the list.
static const char *gpu_load_name(uint32_t next) {
    static const char *const names[] = {"none", "load", "clear", "drop"};
    return next < sizeof(names) / sizeof(*names) ? names[next] : "keep";
}

// The size of the pass with the most images, and with the most draws among
// those: the one at which a program draws its scene. A depth that a pass leaves
// alone is an image too, though it is not loaded, cleared or dropped.
static VkExtent2D gpu_drawn(const GpuTime *t) {
    VkExtent2D area = {0};
    unsigned images = 0, draws = 0;
    for (unsigned i = 0; i < t->count; ++i) {
        const GpuPass *p = &t->passes[i];
        const unsigned n = p->ops.loads + p->ops.clears + p->ops.dont_care +
                           (p->ops.depth > VK_ATTACHMENT_LOAD_OP_DONT_CARE + 1);
        if (n < images || (n == images && p->draws.draws <= draws))
            continue;
        images = n;
        draws = p->draws.draws;
        area = p->area;
    }
    return area;
}

static void gpu_time_report(GpuTime *t) {
    const FrameStats *f = &t->totals;
    unsigned long long frame = ++t->frame;
    const VkExtent2D drawn = gpu_drawn(t);
    gpu_say("compat gpu_time frame=%llu gpu_ns=%llu valid=%u submits=%u passes=%u targets=%u "
            "reopens=%u loads=%u clears=%u dont_care=%u stores=%u resolves=%u dropped=%u drawn=%ux%u\n",
            frame, (unsigned long long)t->ns, !t->invalid && !!f->submits, f->submits, f->passes,
            t->views, t->reopens, f->ops.loads, f->ops.clears, f->ops.dont_care, f->ops.stores,
            f->ops.resolves, f->passes - t->count, drawn.width, drawn.height);
    const int details = t->report_every && frame % t->report_every == 0;
    for (unsigned i = 0; details && i < t->count; ++i) {
        GpuPass *p = &t->passes[i];
        gpu_say("compat gpu_pass frame=%llu submit=%u pass=%u gpu_ns=%llu valid=%u target=%u "
                "reopens=%u width=%u height=%u loads=%u clears=%u dont_care=%u stores=%u resolves=%u "
                "depth_load=%s draws=%u depth_draws=%u depth_equal=%u depth_writes=%u fast=%u vertices=%llu psos=%u pso_first=%08x pso_last=%08x "
                "pipelines=%u sets=%u new_images=%u new_samplers=%u new_buffers=%u images=%u twins=%u exam=%u repeats=%u repeats_first=%u faded=%u read=%llu triangles=%llu shaded=%llu kept=%llu fragments=%llu",
                frame, p->submit, i + 1, (unsigned long long)p->ns, p->valid, p->target, p->reopens,
                p->area.width, p->area.height, p->ops.loads, p->ops.clears, p->ops.dont_care,
                p->ops.stores, p->ops.resolves, gpu_load_name(p->ops.depth), p->draws.draws, p->draws.depth, p->draws.equal, p->draws.writes, p->draws.fast,
                (unsigned long long)p->draws.vertices, p->draws.psos, p->draws.pso_first, p->draws.pso_last,
                p->draws.change.pipelines, p->draws.change.sets, p->draws.change.images, p->draws.change.samplers,
                p->draws.change.buffers, p->draws.change.slots, p->draws.change.twins, p->draws.exam, p->draws.repeats, p->draws.repeats_first, p->draws.faded,
                (unsigned long long)p->work[0], (unsigned long long)p->work[1], (unsigned long long)p->work[2],
                (unsigned long long)p->work[3], (unsigned long long)p->work[4]);
        if (p->colors || p->depth) {
            gpu_say(" formats=");
            for (unsigned j = 0; j < p->colors; ++j)
                gpu_say("%s%u", j ? "," : "", p->formats[j]);
            gpu_say("/%u", p->depth);
            gpu_say(" views=");
            for (unsigned j = 0; j < p->colors; ++j)
                gpu_say("%s%u", j ? "," : "", p->view_ids[j]);
            gpu_say("/%u depth_layout=%u", p->view_ids[8], p->depth_layout);
        }
        if (p->ended_by)
            gpu_say(" ended_by=%s", p->ended_by);
        if (p->draws.early_depth)
            gpu_say(" early_depth=%u", p->draws.early_depth);
        gpu_say("\n");
        if (p->draws.prime.draws)
            gpu_prime_report(frame, i + 1, &p->draws.prime);
        const GpuGap *g = &p->gap;
        gpu_say("compat gpu_gap frame=%llu pass=%u gap_ns=%llu barriers=%u all=%u images=%u "
                "layouts=%u src=%u dst=%u copies=%u dispatches=%u clears=%u\n",
                frame, i + 1, (unsigned long long)p->gap_ns, g->barriers, g->all, g->images, g->layouts,
                g->src, g->dst, g->copies, g->dispatches, g->clears);
    }
    const GpuGap *g = &t->tail;
    if (details)
        gpu_say("compat gpu_gap frame=%llu pass=0 gap_ns=%llu barriers=%u all=%u images=%u "
                "layouts=%u src=%u dst=%u copies=%u dispatches=%u clears=%u\n",
                frame, (unsigned long long)t->tail_ns, g->barriers, g->all, g->images, g->layouts,
                g->src, g->dst, g->copies, g->dispatches, g->clears);
    if (t->recorded)
        gpu_say("compat gpu_record frame=%llu passes=%u record_ns=%llu wait_ns=%llu\n", frame,
                t->recorded, (unsigned long long)t->record_ns, (unsigned long long)t->record_wait_ns);
    t->recorded = 0;
    t->record_ns = t->record_wait_ns = 0;
    t->tail = (GpuGap){0};
    gpu_say_all();
    t->ns = t->tail_ns = t->count = t->views = t->reopens = t->invalid = t->published = 0;
}

static inline void gpu_time_present(GpuStats *s, uint64_t frame, uint64_t submitted) {
    if (s->time && black_delivery_enabled()) {
        const uint64_t api = s->profile_api == 2 ? 12 : s->profile_api == 1 ? 11 : 0;
        black_profiler_event(53, frame, submitted ? submitted : (uint64_t)gpu_clock_ns(), api,
                             s->profile_draws, s->profile_dispatches);
        s->profile_api = s->profile_draws = s->profile_dispatches = 0;
    }
    GpuTime *t = s->time;
    if (!t)
        return;
    t->totals = s->frame;
    t->published = 1;
    if (s->enabled)
        report_gpu(s);
    else
        s->frame = (FrameStats){0};
    if (!t->active)
        gpu_time_report(t);
}

// A frame that continues in another batch reports each part by itself.
static void gpu_time_split(GpuStats *s) {
    s->time->totals = s->frame;
    s->time->published = 1;
    s->frame = (FrameStats){0};
}

// The recording thread hands off the submission here. The actual Vulkan
// call can come later on the driver thread. The caller still owns release.
static inline SubmitTime12 *gpu_batch_submit(GpuTime *t, int release) {
    if (!t || !t->active)
        return NULL;
    GpuBatch *b = &t->batches[t->active - 1];
#ifdef BLACK_DISPLAY
    b->release = release >= 0 ? fcntl(release, F_DUPFD_CLOEXEC, 0) : -1;
#else
    (void)release;
#endif
    b->submit = gpu_clock_ns();
    return &b->call;
}

// When the GPU ran a batch, relative to the events it could be waiting for:
// the previous batch (idle), its own submission (lead) and the compositor
// returning the display image (release). retire is how late the CPU noticed.
static void gpu_batch_report(GpuTime *t, GpuBatch *b) {
    int64_t now = gpu_clock_ns(), release = 0;
    double span = (double)(t->mask >> 1);
#define GPU_DELTA(a, b) ({ double d = (double)(((a) - (b)) & t->mask); (d > span ? d - 2 * span : d) * t->period; })
    double idle = gpu_last_end ? GPU_DELTA(t->ticks[0], gpu_last_end) : 0;
    gpu_last_end = t->ticks[1];
#ifdef BLACK_DISPLAY
    if (b->release >= 0) {
        struct sync_fence_info fence = {0};
        struct sync_file_info info = {.num_fences = 1, .sync_fence_info = (uintptr_t)&fence};
        if (!ioctl(b->release, SYNC_IOC_FILE_INFO, &info) && fence.status == 1)
            release = (int64_t)fence.timestamp_ns - b->submit;
        close(b->release);
        b->release = -1;
    }
#endif
    double lead = 0, retire = 0;
    VkCalibratedTimestampInfoEXT clocks[2] = {
        {.sType = VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_EXT, .timeDomain = VK_TIME_DOMAIN_DEVICE_EXT},
        {.sType = VK_STRUCTURE_TYPE_CALIBRATED_TIMESTAMP_INFO_EXT, .timeDomain = VK_TIME_DOMAIN_CLOCK_MONOTONIC_EXT}};
    uint64_t pair[2], error;
    int known = t->calibrate && !t->calibrate(t->device, 2, clocks, pair, &error);
    if (known) {
        lead = (double)(int64_t)pair[1] + GPU_DELTA(t->ticks[0], pair[0]) - (double)b->submit;
        retire = (double)now - (double)(int64_t)pair[1] - GPU_DELTA(t->ticks[1], pair[0]);
    }
    if (known)
        memcpy(gpu_clocks, pair, sizeof(pair));
#undef GPU_DELTA
    if (black_delivery_enabled()) {
        black_profiler_event(51, b->begin, b->submit, b->call.enter, b->call.leave, gpu_elapsed(t, t->ticks));
        black_profiler_event(52, b->begin, b->submit, known ? (uint64_t)(b->submit + lead) : 0,
                             idle > 0 ? (uint64_t)idle : 0, known ? error : 0);
    }
    fprintf(stderr, "compat gpu_batch frame=%llu busy_ns=%llu idle_ns=%.0f lead_ns=%.0f release_ns=%lld "
            "retire_ns=%.0f calibrated=%d begin_ns=%lld queued_ns=%lld enter_ns=%llu leave_ns=%llu deviation_ns=%llu\n",
            (unsigned long long)t->frame + 1,
            (unsigned long long)gpu_elapsed(t, t->ticks), idle, lead, (long long)release, retire, known,
            (long long)b->begin, (long long)b->submit, (unsigned long long)b->call.enter,
            (unsigned long long)b->call.leave, (unsigned long long)(known ? error : 0));
}

// Short operations are many, so they only have a line for each program from time
// to time. The size is the largest one seen.
static void gpu_op_sum(const GpuOp *o, uint64_t ns) {
    enum { SUMS = 1024, PERIOD = 1 << 16 };
    static struct {
        const char *kind;
        uint32_t pso, count, waits, size[3];
        uint64_t ns;
    } sums[SUMS];
    static uint32_t total;
    const int run = !strcmp(o->kind, "dispatch") || !strcmp(o->kind, "indirect");
    const uint32_t pso = run ? o->pso : 0;
    uint32_t at = (pso ^ (uint32_t)((uintptr_t)o->kind >> 3)) * 0x9e3779b9u >> 22;
    for (unsigned i = 0; i < SUMS && sums[at].kind && (sums[at].kind != o->kind || sums[at].pso != pso); ++i)
        at = (at + 1) % SUMS;
    if (!sums[at].kind || (sums[at].kind == o->kind && sums[at].pso == pso)) {
        sums[at].kind = o->kind;
        sums[at].pso = pso;
        ++sums[at].count;
        sums[at].waits += o->waits;
        sums[at].ns += ns;
        const uint64_t old = (uint64_t)sums[at].size[0] * sums[at].size[1] * sums[at].size[2];
        if ((uint64_t)o->size[0] * o->size[1] * o->size[2] > old)
            memcpy(sums[at].size, o->size, sizeof(o->size));
    }
    if (++total % PERIOD)
        return;
    for (unsigned i = 0; i < SUMS; ++i)
        if (sums[i].kind)
            fprintf(stderr, "compat gpu_op_sum at=%u kind=%s pso=%08x count=%u waits=%u ns=%llu x=%u y=%u z=%u\n", total,
                    sums[i].kind, sums[i].pso, sums[i].count, sums[i].waits, (unsigned long long)sums[i].ns, sums[i].size[0],
                    sums[i].size[1], sums[i].size[2]);
    memset(sums, 0, sizeof(sums));
}

// BLACK_GPU_SPANS=N says when each pass and marked operation of one frame out
// of N ran, in CLOCK_MONOTONIC and in ticks of the GPU, to match them with the
// counters of the GPU that another program samples. It needs BLACK_GPU_STATS.
static unsigned gpu_spans(void) {
    static int every = -1;
    if (every < 0) {
        const char *flag = getenv("BLACK_GPU_SPANS");
        every = flag ? atoi(flag) : 0;
    }
    return every > 0 ? (unsigned)every : 0;
}

static void gpu_span(const GpuTime *t, const char *kind, uint32_t pso, const uint64_t ticks[2], uint32_t x,
                     uint32_t y, uint32_t z) {
    if (!gpu_clocks[1] || !gpu_spans() || t->frame % gpu_spans())
        return;
    const uint64_t late = (gpu_clocks[0] - ticks[0]) & t->mask; // Negative for batches after the last reading.
    const double ago = (late > t->mask >> 1 ? (double)late - (double)t->mask - 1 : (double)late) * t->period;
    gpu_say("compat gpu_span frame=%llu at=%llu tick=%llu ns=%llu kind=%s pso=%08x x=%u y=%u z=%u\n", (unsigned long long)t->frame + 1,
            (unsigned long long)((int64_t)gpu_clocks[1] - (int64_t)ago), (unsigned long long)ticks[0], (unsigned long long)gpu_elapsed(t, ticks), kind, pso, x, y, z);
}

static void gpu_time_complete(GpuTime *t) {
    for (unsigned i = 0; i < t->active; ++i) {
        GpuBatch *b = &t->batches[i];
        if (!t->mask || vkGetQueryPoolResults(t->device, b->pool, 0, 2 + 2 * b->count,
                sizeof(t->ticks), t->ticks, sizeof(uint64_t), VK_QUERY_RESULT_64_BIT)) {
            ++t->invalid;
            continue;
        }
        t->ns += gpu_elapsed(t, t->ticks);
        gpu_batch_report(t, b);
        int shaded = b->shaded && b->count && !vkGetQueryPoolResults(t->device, b->shaded, 0, b->count,
            sizeof(t->shaded), t->shaded, sizeof(t->shaded[0]), VK_QUERY_RESULT_64_BIT);
        for (unsigned j = 0; j < b->count; ++j) {
            GpuPass *p = &t->passes[b->first + j];
            p->ns = gpu_elapsed(t, t->ticks + 2 + 2 * j);
            memset(p->work, 0, sizeof(p->work));
            if (shaded)
                memcpy(p->work, t->shaded[j], sizeof(p->work));
            uint64_t span[2] = {t->ticks[j ? 1 + 2 * j : 0], t->ticks[2 + 2 * j]};
            p->gap_ns = gpu_elapsed(t, span);
            p->valid = 1;
            gpu_span(t, "gap", p->draws.pso_first, span, p->gap.dispatches, p->gap.barriers, p->gap.copies);
            gpu_span(t, p->draws.psos > 1 ? "passes" : "pass", p->draws.pso_first, t->ticks + 2 + 2 * j, p->area.width,
                     p->area.height, p->ops.stores);
        }
        if (b->ops && b->op_count && !vkGetQueryPoolResults(t->device, b->ops, 0, b->op_count,
                sizeof(t->op_ticks), t->op_ticks, sizeof(uint64_t), VK_QUERY_RESULT_64_BIT)) {
            uint64_t last = t->ticks[0];
            unsigned pass = b->first + 1;
            for (unsigned j = 0; j < b->op_count; ++j) {
                GpuOp *o = &t->ops[i][j];
                if (o->pass != pass) {
                    pass = o->pass;
                    last = t->ticks[1 + 2 * (pass - 1 - b->first)];
                }
                uint64_t span[2] = {last, t->op_ticks[j]};
                last = t->op_ticks[j];
                uint64_t ns = gpu_elapsed(t, span);
                if (o->kind) {
                    gpu_op_sum(o, ns);
                    gpu_span(t, o->kind, o->pso, span, o->size[0], o->size[1], o->size[2]);
                }
                if (o->kind && (ns >= 100000 || gpu_ops_mode(gpu_ops_list()) == GPU_OPS_LIST))
                    fprintf(stderr, "compat gpu_op frame=%llu pass=%u kind=%s x=%u y=%u z=%u pso=%08x gpu_ns=%llu\n",
                            (unsigned long long)t->frame + 1, o->pass, o->kind, o->size[0], o->size[1],
                            o->size[2], o->pso, (unsigned long long)ns);
            }
        } else {
            b->missed_marks += b->op_count;
        }
        // The enclosing gaps and passes still have their own timestamps.
        if (b->missed_marks)
            fprintf(stderr, "compat gpu_skipped frame=%llu submit=%u marks=%u\n",
                    (unsigned long long)t->frame + 1, i + 1, b->missed_marks);
        uint64_t tail[2] = {t->ticks[b->count ? 1 + 2 * b->count : 0], t->ticks[1]};
        t->tail_ns += gpu_elapsed(t, tail);
        gpu_span(t, "tail", 0, tail, t->tail.dispatches, t->tail.barriers, t->tail.copies);
    }
    t->active = 0;
    if (t->published)
        gpu_time_report(t);
}
