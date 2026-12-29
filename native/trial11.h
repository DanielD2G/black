#pragma once

// Some things about a pass depend on what only the GPU knows. Drawing its depth
// first pays when its draws hide each other, see prime11.h. Starting from the
// depth of an earlier pass pays when that hides more than the copy costs, see
// seed11.h. Drawing without tiles pays when reading and writing them costs more
// than they save, see untiled12.h. So a pass is drawn in another way now and then,
// and it keeps the one that takes the GPU less time. The rule is in ways11.h. The
// image is always the same.
enum { CLOCKS11 = 64 };

typedef struct Clocks11 {
    // Apart from the queries of the program, which must not notice any of this.
    VkQueryPool pool;
    uint64_t read; // The last batch that looked for times.
    struct {
        uint64_t batch; // The one that writes its two timestamps, or zero.
        Pass11 *pass;
        uint8_t part, turn;
    } clocks[CLOCKS11];
} Clocks11;

static void free_clocks11(Gpu *g) {
    struct Record11 *q = g->record11;
    if (q->clocks)
        vkDestroyQueryPool(g->device, q->clocks->pool, NULL);
    free(q->clocks);
    q->clocks = NULL;
}

// Without a pool nothing is measured, and every pass is drawn in the usual way.
static int measures11(Gpu *g) {
    struct Record11 *q = g->record11;
    if (!q->clocks && g->tick_hz && (q->clocks = calloc(1, sizeof(*q->clocks)))) {
        VkQueryPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
            .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = 2 * CLOCKS11};
        if (vkCreateQueryPool(g->device, &info, NULL, &q->clocks->pool))
            q->clocks->pool = VK_NULL_HANDLE;
    }
    return q->clocks && q->clocks->pool;
}

static void say_trial11(const Gpu *g, const Pass11 *p, unsigned before, int part) {
    const Passes11 *all = &g->record11->memory;
    const PassKey11 *key = &all->keys[p - all->passes];
    const Choice11 *c = &p->choice;
    const double us = 1e6 / g->tick_hz;
    fprintf(stderr, "compat tuned11 pass=%08x.%u frame=%llu draws=%u best=%u best_us=%.1f other=%u other_us=%.1f now=%u wait=%u\n",
            mix_pass11(key->fb, key->clears), key->nth, (unsigned long long)g->stats.time->frame, c->draws / 16, before,
            length11(&c->times[BETWEEN11]) * us, c->other, length11(&c->times[part == AFTER11 ? MORE11 : ONCE11]) * us, c->best,
            c->ways[c->best == before ? c->other : before].wait);
}

static void read_clocks11(Gpu *g, Clocks11 *t) {
    if (t->read == g->batch)
        return;
    t->read = g->batch;
    for (unsigned i = 0; i < CLOCKS11; ++i) {
        if (!t->clocks[i].batch || in_flight(g, t->clocks[i].batch))
            continue;
        t->clocks[i].batch = 0;
        uint64_t at[2];
        if (!t->clocks[i].part || vkGetQueryPoolResults(g->device, t->pool, 2 * i, 2, sizeof(at), at, sizeof(*at),
                                                        VK_QUERY_RESULT_64_BIT))
            continue;
        Pass11 *p = t->clocks[i].pass;
        const unsigned before = p->choice.best;
        const int part = time_use11(&p->choice, t->clocks[i].part, t->clocks[i].turn, (at[1] - at[0]) & g->tick_mask);
        if (part && g->stats.time)
            say_trial11(g, p, before, part);
    }
}

static int free_clock11(const Clocks11 *t) {
    for (int i = 0; i < CLOCKS11; ++i)
        if (!t->clocks[i].batch)
            return i;
    return -1;
}

// Chooses how the pass that opens is drawn. One that was never measured draws its
// depth first when that looks worthwhile, starts from another depth when it can,
// and leaves the tiles to the driver.
static TrialMark11 begin_trial11(Gpu *g, int seeds) {
    struct Record11 *q = g->record11;
    Clocks11 *t = q->clocks;
    const int mode = untiled_mode11(g), off = trial_off12(TRIAL_UNTILED12 | TRIAL_ALL_UNTILED12);
    const unsigned usual = DEPTH_FIRST11 | (seeds ? SEEDED11 : 0) | (mode == 2 ? UNTILED11 : 0);
    if (t)
        read_clocks11(g, t);
    // What was measured until now does not go with what comes after the pause.
    if (off && q->known && q->known->choice.part)
        leave_try11(&q->known->choice);
    q->clock = !off && t && t->pool && q->known ? free_clock11(t) : -1;
    q->way = choose_way11(&q->memory, q->known, g->batch, usual, q->clock >= 0, &q->part);
    if (mode != 1)
        q->way = (q->way & ~UNTILED11) | (usual & UNTILED11);
    if (!q->part)
        return (TrialMark11){0};
    t->clocks[q->clock].batch = g->batch;
    t->clocks[q->clock].pass = q->known;
    t->clocks[q->clock].part = 0;
    t->clocks[q->clock].turn = q->known->choice.turn;
    const uint32_t first = 2 * (uint32_t)q->clock;
    vkCmdResetQueryPool(g->cmd, t->pool, first, 2);
    return (TrialMark11){.pool = t->pool, .first = first};
}

// The pass is complete, and what it could have done is known.
static void end_trial11(Gpu *g) {
    struct Record11 *q = g->record11;
    const Opening11 *o = &g->draw->opening;
    // The driver does not use tiles for a single draw.
    if (q->draws > 1 && untiled_mode11(g) == 1 && untiled_pass12(g, &o->layout, o->pass))
        q->offers |= UNTILED11;
    if (q->offers && measures11(g) && !q->known)
        q->known = keep_pass11(&q->memory, &q->pass, g->batch);
    if (q->known && end_use11(&q->known->choice, q->part, q->way, q->drawn, q->offers, q->draws))
        q->clocks->clocks[q->clock].part = (uint8_t)q->part;
}
