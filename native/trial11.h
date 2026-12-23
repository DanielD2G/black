#pragma once

// Whether it pays to draw the depth of a pass first depends on how much its
// draws hide from each other, which only the GPU knows. So a pass that looks
// worthwhile is drawn both ways in turn every now and then, and keeps the one
// that takes the GPU less time. The image is the same either way.
enum { TRIALS11 = 16, TRIAL_USES11 = 16, TRIAL_PERIOD11 = 256, TRIAL_CLOCKS11 = 8 };

typedef struct Trial11 {
    VkFramebuffer pass;
    uint64_t batch; // The last one that used it.
    unsigned uses;
    int best, now; // Whether the depth goes first, as a rule and this time.
    uint64_t ticks[2];
    unsigned results[2];
    struct {
        QueryClock *clock;
        int primed;
    } clocks[TRIAL_CLOCKS11];
} Trial11;

static void restart_trial11(Trial11 *t) {
    t->uses = 0;
    memset(t->ticks, 0, sizeof(t->ticks));
    memset(t->results, 0, sizeof(t->results));
}

static void drop_trial11(Trial11 *t) {
    for (unsigned i = 0; i < TRIAL_CLOCKS11; ++i)
        black_gpu_clock_release11(t->clocks[i].clock);
    memset(t, 0, sizeof(*t));
}

static Trial11 *find_trial11(Trial11 *trials, VkFramebuffer pass) {
    if (!trials)
        return NULL;
    for (unsigned i = 0; i < TRIALS11; ++i)
        if (trials[i].pass == pass)
            return &trials[i];
    return NULL;
}

// Its depth goes first until something is measured.
static void add_trial11(Gpu *g, VkFramebuffer pass) {
    struct Record11 *q = g->record11;
    if (!g->tick_hz || prime_mode11() != 1 || find_trial11(q->trials, pass))
        return;
    if (!q->trials && !(q->trials = calloc(TRIALS11, sizeof(*q->trials))))
        return;
    Trial11 *trials = q->trials, *oldest = trials;
    for (unsigned i = 1; i < TRIALS11; ++i)
        if (trials[i].batch < oldest->batch)
            oldest = &trials[i];
    drop_trial11(oldest);
    oldest->pass = pass;
    oldest->batch = g->batch;
    oldest->best = oldest->now = 1;
}

static void read_trial11(Trial11 *t) {
    for (unsigned i = 0; i < TRIAL_CLOCKS11; ++i) {
        QueryClock *clock = t->clocks[i].clock;
        // The query pages hold the other two until the GPU is done.
        if (!clock || clock->refs != 1)
            continue;
        if (t->uses <= TRIAL_PERIOD11 / 2 && clock->ticks[1] > clock->ticks[0]) {
            t->ticks[t->clocks[i].primed] += clock->ticks[1] - clock->ticks[0];
            ++t->results[t->clocks[i].primed];
        }
        black_gpu_clock_release11(clock);
        t->clocks[i].clock = NULL;
    }
}

// Reserves the timestamps before the pass opens, where pools can be reset.
static int mark_trial11(Gpu *g, Trial11 *t, TrialMark11 *mark) {
    unsigned i = 0;
    while (i < TRIAL_CLOCKS11 && t->clocks[i].clock)
        ++i;
    if (i == TRIAL_CLOCKS11)
        return VK_SUCCESS;
    if (!g->queries)
        CHECK(query_page(g, &g->queries));
    if (!g->writing)
        reset_queries(g);
    QueryPage *p = g->writing;
    if (p->count + 2 > QUERY_PAGE_SIZE) {
        if (!p->next) {
            CHECK(query_page(g, &p->next));
            vkCmdResetQueryPool(g->cmd, p->next->pool, 0, QUERY_PAGE_SIZE);
            p->next->dirty = 0;
        }
        g->writing = p = p->next;
    }
    QueryClock *clock = calloc(1, sizeof(*clock));
    if (!clock)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    clock->refs = 3;
    t->clocks[i].clock = clock;
    t->clocks[i].primed = t->now;
    *mark = (TrialMark11){p->pool, p->count};
    for (uint32_t part = 0; part < 2; ++part) {
        p->writes[p->count].clock = clock;
        p->writes[p->count++].part = part;
    }
    return VK_SUCCESS;
}

// Chooses how this pass is drawn. A pass without a trial is measured once
// a run of it has looked worthwhile.
static int begin_trial11(Gpu *g, VkFramebuffer pass, TrialMark11 *mark) {
    struct Record11 *q = g->record11;
    q->first_pays = 1;
    *mark = (TrialMark11){0};
    Trial11 *t = find_trial11(q->trials, pass);
    if (!t)
        return VK_SUCCESS;
    t->batch = g->batch;
    read_trial11(t);
    if (t->uses == TRIAL_PERIOD11)
        restart_trial11(t);
    unsigned use = t->uses++;
    if (t->results[0] >= TRIAL_USES11 / 4 && t->results[1] >= TRIAL_USES11 / 4)
        t->best = t->ticks[1] * t->results[0] < t->ticks[0] * t->results[1];
    // In pairs of either order, so that a slow change of the scene or of the clocks weighs on both.
    q->first_pays = t->now = use < TRIAL_USES11 ? (use ^ (use >> 1)) & 1 : t->best;
    return use < TRIAL_USES11 ? mark_trial11(g, t, mark) : VK_SUCCESS;
}

static void free_trials11(struct Record11 *q) {
    for (unsigned i = 0; q->trials && i < TRIALS11; ++i)
        drop_trial11(&q->trials[i]);
    free(q->trials);
}
