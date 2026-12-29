#pragma once
#include "ways11.h"

// An Adreno draws a pass in tiles or directly into memory, see untiled12.h. The
// faster way depends on what its draws cover and how often, which only the GPU
// knows. So a pass of Direct3D 12 tries the way of the driver now and then, as
// ways11.h has it, and keeps the one that takes less time. Until then it has no
// tiles.
//
// The way is chosen when the pass ends. The driver learns it no sooner, and by
// then it is known how much the pass draws. The images alone do not tell a
// loading screen from a forest, nor the halves of a pass that was cut from others.
enum { TUNED12 = 1024, TUNED_SET12 = 16, SPOTS12 = 1024, SPOT_TRIES12 = 8, TUNE_CLOCKS12 = 64, TUNE_ONCE12 = 6, TUNE_IDLE12 = 240,
       CYCLE12 = 16 };

typedef struct {
    uint64_t frame; // The last one that had it.
    uint32_t use;   // Which one of the frames with its images that was.
    Choice11 choice;
} Tuned12;

// The passes of a frame with the same images, in order. Their time has to be
// taken from the start, when nobody knows yet what they draw. So each one leaves
// word for the frame where it should come again, with a bit for each that could
// begin a try, for each that is in the middle of one, and for each of these that
// will take the other way. What is drawn there may come in turns, with another
// number of draws in each. So that is not always the next frame with these images,
// but as many later as the last time.
typedef struct {
    uint64_t hopes, needs, others;
} Word12;

typedef struct {
    uint64_t what, frame;
    uint32_t opened, uses; // How many passes the last frame had, and how many frames had any.
    Word12 words[CYCLE12];
} Spot12;

typedef struct Tuner12 {
    VkQueryPool pool; // Null when there is none, and nothing is measured then.
    uint64_t frame, tried; // The last frame, and the last one with a pass in another way than its best one.
    unsigned measured; // How many passes of this frame.
    // The number of the open pass in its frame, and of the first one that may try something.
    unsigned place, first;
    // The open pass: its images, its place among those with the same ones, and its
    // clock or -1. Once it is chosen, what it draws, whether the driver chooses its
    // way, what its time is for, and after how many uses of its images it came again.
    int open, chosen, tuned, driver, drawn, refused, clock;
    unsigned part, nth, turns;
    uint64_t what;
    Spot12 *spot;
    struct {
        uint64_t batch; // Zero when it is free.
        uint16_t tuned;
        uint8_t part, turn;
    } clocks[TUNE_CLOCKS12];
    Spot12 spots[SPOTS12];
    uint64_t names[TUNED12];
    Tuned12 passes[TUNED12];
} Tuner12;

static void free_tuner12(Gpu *g) {
    if (g->draw->tuner12)
        vkDestroyQueryPool(g->device, g->draw->tuner12->pool, NULL);
    free(g->draw->tuner12);
}

static int tunes12(const Gpu *g) {
    static int on = -1;
    if (on < 0)
        on = !getenv("BLACK_UNTILED12");
    return on && g->tiles.adreno && g->geometry12 && g->tick_hz && !g->secondary12 &&
           !trial_off12(TRIAL_UNTILED12 | TRIAL_ALL_UNTILED12);
}

static Tuner12 *new_tuner12(Gpu *g) {
    Tuner12 *t = calloc(1, sizeof(*t));
    VkQueryPoolCreateInfo info = {.sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
        .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = 2 * TUNE_CLOCKS12};
    if (t && vkCreateQueryPool(g->device, &info, NULL, &t->pool))
        t->pool = VK_NULL_HANDLE;
    return g->draw->tuner12 = t;
}

#define MIX12(value) (key = (key ^ (uint64_t)(value)) * 0x9e3779b97f4a7c15, key ^= key >> 29)
static uint64_t pass_identity12(const Gpu *g, const TileTargets *targets, unsigned mask, uint32_t idle) {
    const TileLayout *layout = &targets->layout;
    const VkExtent2D size = g->draw->area.extent;
    uint64_t key = 0xcbf29ce484222325 ^ mask;
    MIX12((uint64_t)size.width << 32 | size.height);
    MIX12((uint64_t)idle << 32 | layout->depth);
    for (unsigned i = 0; i < layout->count; ++i) {
        MIX12(layout->formats[i]);
        MIX12((uintptr_t)targets->colors[i]);
    }
    MIX12((uintptr_t)targets->depth);
    return key | 1;
}

// In steps of a quarter of each power of two, and one by one below eight.
static uint64_t tuned_name12(uint64_t what, uint32_t draws) {
    const unsigned top = 31 - (unsigned)__builtin_clz(draws | 4);
    uint64_t key = what;
    MIX12(draws < 4 ? draws : 4 * top + (draws >> (top - 2) & 3));
    return key | 1;
}
#undef MIX12

static Spot12 *find_spot12(Tuner12 *t, uint64_t what) {
    Spot12 *oldest = NULL;
    for (unsigned i = 0; i < SPOT_TRIES12; ++i) {
        Spot12 *s = &t->spots[((what >> 40) + i) % SPOTS12];
        if (s->what == what) {
            if (s->frame != t->frame) {
                s->opened = 0;
                s->words[s->uses++ % CYCLE12] = (Word12){0};
            }
            s->frame = t->frame;
            return s;
        }
        if (!oldest || s->frame < oldest->frame)
            oldest = s;
    }
    if (oldest->what && oldest->frame == t->frame)
        return NULL;
    *oldest = (Spot12){.what = what, .frame = t->frame};
    return oldest;
}

// Those of a frame that share everything keep their order. Without `add` it is
// only looked for.
static int find_tuned12(Tuner12 *t, uint64_t name, int add) {
    const int set = (int)((name >> 32) % (TUNED12 / TUNED_SET12)) * TUNED_SET12;
    int oldest = -1;
    for (int i = set; i < set + TUNED_SET12; ++i)
        if (t->names[i] == name && t->passes[i].frame != t->frame)
            return i;
    for (int i = set; add && i < set + TUNED_SET12; ++i)
        if ((!t->names[i] || t->passes[i].frame + TUNE_IDLE12 < t->frame) &&
            (oldest < 0 || t->passes[i].frame < t->passes[oldest].frame))
            oldest = i;
    if (oldest >= 0) {
        // Times of the old one may still arrive.
        const uint8_t turn = t->passes[oldest].choice.turn;
        t->names[oldest] = name;
        t->passes[oldest] = (Tuned12){.frame = t->frame - 1, .choice = {.turn = turn + 1}};
    }
    return oldest;
}

static void say_tuned12(const Gpu *g, const Tuner12 *t, unsigned at, unsigned before, int part) {
    const Choice11 *c = &t->passes[at].choice;
    const double us = 1e6 / (double)g->tick_hz, best = length11(&c->times[BETWEEN11]) * us;
    const double other = length11(&c->times[part == AFTER11 ? MORE11 : ONCE11]) * us;
    fprintf(stderr, "compat tuned12 pass=%016llx frame=%llu draws=%u driver_us=%.1f direct_us=%.1f direct=%u wait=%u\n",
            (unsigned long long)t->names[at], (unsigned long long)t->frame, c->draws / 16, before & UNTILED11 ? other : best,
            before & UNTILED11 ? best : other, !!(c->best & UNTILED11), c->ways[c->best ^ UNTILED11].wait);
}

static void read_tuner12(Gpu *g, Tuner12 *t) {
    for (unsigned i = 0; i < TUNE_CLOCKS12; ++i) {
        if (!t->clocks[i].batch || in_flight(g, t->clocks[i].batch))
            continue;
        t->clocks[i].batch = 0;
        uint64_t at[2];
        if (!t->clocks[i].part || vkGetQueryPoolResults(g->device, t->pool, 2 * i, 2, sizeof(at), at, sizeof(*at),
                                                        VK_QUERY_RESULT_64_BIT))
            continue;
        Choice11 *c = &t->passes[t->clocks[i].tuned].choice;
        const unsigned before = c->best;
        const int part = time_use11(c, t->clocks[i].part, t->clocks[i].turn, (at[1] - at[0]) & g->tick_mask);
        if (part && g->stats.enabled)
            say_tuned12(g, t, t->clocks[i].tuned, before, part);
    }
}

static void start_clock12(Gpu *g, Tuner12 *t) {
    for (int i = 0; i < TUNE_CLOCKS12; ++i) {
        if (t->clocks[i].batch)
            continue;
        t->clocks[i].batch = g->batch;
        t->clocks[i].part = RESTS11;
        t->clock = i;
        ++t->measured;
        vkCmdResetQueryPool(g->cmd, t->pool, 2 * i, 2);
        vkCmdWriteTimestamp(g->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, t->pool, 2 * i);
        return;
    }
}

// Only one pass of a frame tries another way, so that no frame takes much longer.
// The next frame goes on with it or with those after it, and starts over when none
// of them wants to. The first passes of a big frame would leave no turn for the last.
static int has_turn12(const Tuner12 *t) { return t->tried != t->frame && t->place >= t->first; }

// Whether the pass that opens should have a clock. Only a few tries begin in each
// frame, as the timestamps cost a little too.
static int wants_clock12(const Tuner12 *t) {
    if (t->nth >= 64)
        return 0;
    const uint64_t bit = UINT64_C(1) << t->nth;
    const Word12 *word = &t->spot->words[t->spot->uses % CYCLE12];
    if (word->needs & bit)
        return !(word->others & bit) || has_turn12(t);
    return word->hopes & bit && t->measured < TUNE_ONCE12;
}

// Called right before the pass opens.
static void open_tuner12(Gpu *g, const TileTargets *targets, unsigned mask, uint32_t idle) {
    Tuner12 *t = g->draw->tuner12;
    if (t)
        t->open = 0;
    if (!tunes12(g) || (!t && !(t = new_tuner12(g))) || !t->pool)
        return;
    if (t->frame != g->frames + 1) {
        if (t->tried != t->frame)
            t->first = 0;
        t->frame = g->frames + 1;
        t->measured = t->place = 0;
        read_tuner12(g, t);
    }
    t->open = 1;
    ++t->place;
    t->chosen = t->driver = t->drawn = t->refused = 0;
    t->clock = t->tuned = -1;
    t->part = RESTS11;
    t->what = pass_identity12(g, targets, mask, idle);
    t->spot = find_spot12(t, t->what);
    t->nth = t->spot ? t->spot->opened++ : 64;
    if (wants_clock12(t))
        start_clock12(g, t);
}

// Whether the driver chooses the way of the open pass, if it ended with what it has drawn.
static int leaves_to_driver12(const Gpu *g) {
    Tuner12 *t = g->draw->tuner12;
    if (!t || !t->open)
        return 0;
    if (t->chosen)
        return t->driver;
    const int at = find_tuned12(t, tuned_name12(t->what, g->tiles.load.draws), 0);
    return at >= 0 && t->passes[at].choice.choices && !(t->passes[at].choice.best & UNTILED11);
}

// Called with all the draws of the pass recorded, and with the pass still open.
static void choose_tuner12(Gpu *g) {
    Tuner12 *t = g->draw->tuner12;
    if (!t || !t->open)
        return;
    t->chosen = 1;
    // The driver uses no tiles for a single draw.
    if (g->tiles.load.draws < 2 || (t->tuned = find_tuned12(t, tuned_name12(t->what, g->tiles.load.draws), 1)) < 0)
        return;
    Tuned12 *p = &t->passes[t->tuned];
    Choice11 *c = &p->choice;
    // It comes back, maybe to another scene.
    if (t->frame - p->frame > TUNE_IDLE12) {
        leave_try11(c);
        hurry_tries11(c, TRY_SOON11);
    }
    p->frame = t->frame;
    if (t->spot) {
        t->turns = c->choices ? t->spot->uses - p->use : 1;
        p->use = t->spot->uses;
    }
    const unsigned way = next_way11(c, t->clock >= 0, has_turn12(t), &t->part) | (UNTILED11 & ~c->choices);
    if (tries_other11(t->part))
        t->tried = t->frame, t->first = t->place;
    t->driver = !(way & UNTILED11);
}

// Called right after the pass.
static void close_tuner12(Gpu *g) {
    Tuner12 *t = g->draw->tuner12;
    if (!t || !t->open)
        return;
    t->open = 0;
    if (t->clock >= 0)
        vkCmdWriteTimestamp(g->cmd, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, t->pool, 2 * t->clock + 1);
    unsigned next = RESTS11, begun = 0;
    if (t->tuned >= 0) {
        Choice11 *c = &t->passes[t->tuned].choice;
        // The device has no pipeline for the empty draw with these images when it was refused.
        if (end_use11(c, t->part, t->driver ? 0 : UNTILED11, t->drawn ? UNTILED11 : 0, t->refused ? 0 : UNTILED11,
                      g->tiles.load.draws)) {
            t->clocks[t->clock].tuned = (uint16_t)t->tuned;
            t->clocks[t->clock].part = (uint8_t)t->part;
            t->clocks[t->clock].turn = c->turn;
        }
        next = next_part11(c);
        begun = c->part > BEFORE11 || c->drawn;
    }
    t->clock = -1;
    if (!next || t->nth >= 64)
        return;
    const uint32_t later = t->turns && t->turns < CYCLE12 ? t->turns : 1;
    const uint64_t bit = UINT64_C(1) << t->nth;
    Word12 *word = &t->spot->words[(t->spot->uses + later) % CYCLE12];
    *(begun ? &word->needs : &word->hopes) |= bit;
    if (tries_other11(next))
        word->others |= bit;
}

static int measured12(const Gpu *g) { return g->draw->tuner12 && g->draw->tuner12->open && g->draw->tuner12->clock >= 0; }
