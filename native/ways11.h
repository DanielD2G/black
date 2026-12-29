#pragma once
#include <stdint.h>
#include <string.h>

// What is remembered of a D3D11 pass from one frame to the next, and how one of
// the ways to draw it is chosen. Nothing here needs a GPU, so that
// tools/tests/ways11.c can test it with times of its own.

// The ways to draw a pass. They combine, but one that starts from the depth of
// another pass has no use for its own depth going first.
enum { DEPTH_FIRST11 = 1, UNTILED11 = 2, SEEDED11 = 4, WAYS11 = 8 };

// The image is the same in all of them, so the best way is the one that takes the
// GPU less time, and only the GPU knows which. A pass is drawn in the best one so
// far, and now and then it tries another:
//
//   8 uses in the best way, 1 in the other, 8 in the best,
//   and unless that one took clearly longer than all the rest,
//   8 uses in the other way, 8 in the best.
//
// What a pass draws may change meanwhile, and in some games it takes turns: one
// shadow map in each frame, for example. Eight uses in a row see up to eight turns.
// Some of them come twice, so the sum of their times depends on where the eight
// start, but the shortest and the longest one do not, and those decide. The other
// way only becomes the best when it took less time than the best one both before
// and after, so a change of the scene does not count for it.
//
// Something heavy may also come only every ten or twenty uses, or while another
// pass had its turn. Then a way could win because its eight uses missed it. So it
// may not be clearly slower either when the longest use of each eight is left out.
//
// A way that lost waits for TRY_SOON11 uses of the pass, and for twice as many
// each time that it loses again, up to TRY_LATE11. It waits longer when it is so
// slow that trying it would take more than one part in TRY_SHARE11 of the time of
// the pass, but only TRY_SLOW11 times as long. A single use may have taken long for
// another reason. The waits start over when another way becomes the best, and when
// the pass draws much more or much less than it did.
enum { TRY_USES11 = 8, TRY_SOON11 = 256, TRY_LATE11 = 1024, TRY_SHARE11 = 1024, TRY_SLOW11 = 4,
       TRY_LATENCY11 = 64, TRY_MISSES11 = 16, TRY_AWAY11 = 240 };

// The parts of a try, in order.
enum { RESTS11, BEFORE11, ONCE11, BETWEEN11, MORE11, AFTER11, PARTS11 };

typedef struct {
    float least, second, most; // The shortest and the two longest ones.
    unsigned count;
} Times11;

typedef struct {
    uint32_t uses; // Of the pass so far.
    uint32_t draws, shape; // 16 times what it draws lately, and that when the waits last started over.
    // The ways that it ever could take, those that it offers lately, and the best.
    uint8_t choices, offers, best;
    // The open try. `drawn` counts the uses of its part, and `turn` tells its times
    // from those of an older one. `missed` counts the last uses that were not like
    // the others.
    uint8_t other, part, drawn, turn, missed;
    uint32_t last; // The use that was timed last.
    Times11 times[PARTS11];
    struct {
        uint32_t tried, wait;
    } ways[WAYS11];
} Choice11;

// A pass of a frame, as the next frame can tell it from the others. Several
// passes may draw on the same images, and which of them come can change from one
// frame to the next. What a pass clears tells the one that draws a scene from
// those that add something to it, wherever they are.
typedef struct {
    const void *fb;
    uint32_t clears;
    uint16_t nth;    // Among those of the batch with the same images and clears.
    uint16_t seeded; // It could start from the depth of another one, see seed11.h.
} PassKey11;

enum { PASSES11 = 512, PLACES11 = 8, OPENS11 = 512, LONG_RUNS11 = 64, PASS_AWAY11 = 16, FEW11 = 4 };

typedef struct {
    uint64_t batch; // The last one that had it.
    // A bit for each of its long runs, in order: whether laying down the depth
    // first was worth it the last time, and whether that is known.
    uint64_t worth, judged;
    Choice11 choice;
} Pass11;

typedef struct {
    const void *fb;
    uint64_t batch;
    uint32_t clears, count;
} OpenCount11;

typedef struct {
    OpenCount11 opens[OPENS11];
    PassKey11 keys[PASSES11];
    Pass11 passes[PASSES11];
    uint64_t tried; // The last batch that drew a pass in another way than its best one.
} Passes11;

static uint32_t mix_pass11(const void *fb, uint64_t rest) {
    return (uint32_t)(((uintptr_t)fb ^ rest * UINT64_C(0xff51afd7ed558ccd)) * UINT64_C(0x9e3779b97f4a7c15) >> 32);
}

static PassKey11 name_pass11(Passes11 *all, uint64_t batch, const void *fb, uint32_t clears, int seeded) {
    PassKey11 key = {.fb = fb, .clears = clears, .seeded = seeded != 0};
    const uint32_t at = mix_pass11(fb, clears);
    for (unsigned i = 0; i < OPENS11; ++i) {
        OpenCount11 *o = &all->opens[(at + i) % OPENS11];
        // What an earlier batch left is free.
        if (o->batch != batch)
            *o = (OpenCount11){fb, batch, clears, 0};
        if (o->fb == fb && o->clears == clears) {
            key.nth = (uint16_t)o->count++;
            break;
        }
    }
    return key;
}

// The name of a pass in a smaller memory. A program may draw many shadow maps on the
// same images, one after another, and after the first few they share a name, or they
// would leave no place for the other passes.
static PassKey11 short_name11(PassKey11 key) {
    key.nth = key.nth < FEW11 ? key.nth : FEW11;
    key.seeded = 0;
    return key;
}

// The first of the PLACES11 that a pass can take.
static unsigned place_pass11(const PassKey11 *key) {
    const uint64_t rest = (uint64_t)key->clears << 32 | (uint32_t)key->nth << 16 | key->seeded;
    return mix_pass11(key->fb, rest) % (PASSES11 / PLACES11) * PLACES11;
}

// What is best may be something else now.
static void hurry_tries11(Choice11 *c, uint32_t wait) {
    for (unsigned way = 0; way < WAYS11; ++way)
        if (c->ways[way].wait > wait)
            c->ways[way].wait = wait;
}

// The pass goes back to its best way. What was measured counts for nothing.
static void leave_try11(Choice11 *c) {
    c->part = RESTS11;
    c->drawn = 0;
    ++c->turn;
}

static Pass11 *find_pass11(Passes11 *all, const PassKey11 *key, uint64_t batch) {
    for (unsigned i = 0, at = place_pass11(key); i < PLACES11; ++i) {
        if (memcmp(&all->keys[at + i], key, sizeof(*key)))
            continue;
        Pass11 *p = &all->passes[at + i];
        // It comes back, maybe to another scene.
        if (batch - p->batch > TRY_AWAY11) {
            leave_try11(&p->choice);
            hurry_tries11(&p->choice, 0);
        }
        p->batch = batch;
        return p;
    }
    return NULL;
}

// Takes the place of the one that has been away for longest. There is none when
// all of them came lately. Each would lose its place before it comes again.
static Pass11 *keep_pass11(Passes11 *all, const PassKey11 *key, uint64_t batch) {
    const unsigned first = place_pass11(key);
    unsigned at = first;
    for (unsigned i = first + 1; i < first + PLACES11; ++i)
        if (all->passes[i].batch < all->passes[at].batch)
            at = i;
    if (all->keys[at].fb && batch - all->passes[at].batch < PASS_AWAY11)
        return NULL;
    // Times of the old one may still arrive.
    const uint8_t turn = all->passes[at].choice.turn;
    all->keys[at] = *key;
    all->passes[at] = (Pass11){.batch = batch, .choice = {.turn = turn + 1}};
    return &all->passes[at];
}

static void judge_run11(Pass11 *p, unsigned run, int worth) {
    if (run >= LONG_RUNS11)
        return;
    const uint64_t bit = UINT64_C(1) << run;
    p->judged |= bit;
    p->worth = worth ? p->worth | bit : p->worth & ~bit;
}

// Negative when it is not known.
static int run_worth11(const Pass11 *p, unsigned run) {
    if (!p || run >= LONG_RUNS11 || !(p->judged >> run & 1))
        return -1;
    return p->worth >> run & 1;
}

static int sound_way11(unsigned way) {
    return (way & (DEPTH_FIRST11 | SEEDED11)) != (DEPTH_FIRST11 | SEEDED11);
}

static unsigned part_uses11(unsigned part) { return part == ONCE11 ? 1 : TRY_USES11; }

static int tries_other11(unsigned part) { return part == ONCE11 || part == MORE11; }

static void start_part11(Choice11 *c, unsigned part) {
    c->part = (uint8_t)part;
    c->drawn = 0;
    c->times[part] = (Times11){0};
}

static int start_try11(Choice11 *c) {
    for (unsigned change = 1; change < WAYS11; ++change) {
        unsigned way = c->best ^ change;
        if (change & ~c->offers || (!sound_way11(way) && c->offers & DEPTH_FIRST11))
            continue;
        if (!sound_way11(way))
            way &= ~DEPTH_FIRST11;
        if (c->uses - c->ways[way].tried < c->ways[way].wait)
            continue;
        c->other = (uint8_t)way;
        start_part11(c, BEFORE11);
        return 1;
    }
    return 0;
}

// Nothing was learned. It is not worth another try right away.
static void fail_try11(Choice11 *c) {
    leave_try11(c);
    c->ways[c->other].tried = c->uses;
    if (c->ways[c->other].wait < TRY_SOON11)
        c->ways[c->other].wait = TRY_SOON11;
}

// What the time of the next use would be for, or zero when it would tell nothing.
static unsigned next_part11(Choice11 *c) {
    if (!c->part && !start_try11(c))
        return RESTS11;
    if (c->drawn < part_uses11(c->part))
        return c->part;
    // What comes after these depends on times that arrive some uses later, or never.
    return c->part == BETWEEN11 || c->part == AFTER11 ? RESTS11 : c->part + 1u;
}

// The way for a new use of the pass. `part` is what its time is for, or zero when
// nobody asks for it. `timed` tells whether it can be measured, and `turn`
// whether another way may be tried now.
static unsigned next_way11(Choice11 *c, int timed, int turn, unsigned *part) {
    ++c->uses;
    *part = RESTS11;
    // One that cannot be measured begins no try. It may still end one whose times
    // do not arrive.
    const unsigned next = timed || c->part ? next_part11(c) : RESTS11;
    if (c->part && !next && c->uses - c->last > TRY_LATENCY11)
        fail_try11(c);
    if (!timed || !next || (tries_other11(next) && !turn))
        return c->best;
    if (next != c->part)
        start_part11(c, next);
    ++c->drawn;
    c->last = c->uses;
    *part = next;
    return tries_other11(next) ? c->other : c->best;
}

// The way for a new use of a pass. `usual` is what one does that was never
// measured, or that nothing is known of. Only one pass of a batch tries something
// else, so that no frame takes much longer.
static unsigned choose_way11(Passes11 *all, Pass11 *p, uint64_t batch, unsigned usual, int timed, unsigned *part) {
    unsigned way = usual;
    *part = RESTS11;
    if (p) {
        way = next_way11(&p->choice, timed, all->tried != batch, part) | (usual & ~p->choice.choices);
        if (tries_other11(*part))
            all->tried = batch;
    }
    return sound_way11(way) ? way : way & ~DEPTH_FIRST11;
}

static int alike11(uint32_t a, uint32_t b) {
    const uint32_t less = a < b ? a : b;
    return a + b - 2 * less <= less / 4 + 64;
}

// A use of the pass is over. It was asked to take a way, it could take the
// `offers`, and it was drawn in another way maybe. Then its time says nothing, and
// another use has to give it. Returns whether the time counts.
static int end_use11(Choice11 *c, unsigned part, unsigned asked, unsigned drawn, unsigned offers, uint32_t draws) {
    c->draws = c->draws ? c->draws - c->draws / 16 + draws : 16 * draws;
    if (!alike11(c->draws, c->shape)) {
        c->shape = c->draws;
        hurry_tries11(c, TRY_SOON11);
    }
    const unsigned fresh = offers & ~c->choices;
    if (fresh) {
        // Until it is measured, the pass goes on as it did.
        c->choices |= fresh;
        c->offers = (uint8_t)offers;
        c->best |= fresh & asked;
        if (!sound_way11(c->best))
            c->best &= ~DEPTH_FIRST11;
        leave_try11(c);
        return 0;
    }
    if (offers == c->offers && !(asked & offers & ~drawn)) {
        c->missed = 0;
        return part != RESTS11;
    }
    if (part)
        --c->drawn;
    if (++c->missed == TRY_MISSES11) {
        c->missed = 0;
        c->offers = (uint8_t)offers;
        if (c->part)
            fail_try11(c);
    }
    return 0;
}

static float less11(float a, float b) { return a < b ? a : b; }

static float length11(const Times11 *t) { return (t->least + t->most) / 2; }

static float usual11(const Times11 *t) { return (t->least + t->second) / 2; }

// The times of all its uses are here. Goes on with the other way or ends the try.
static int judge_try11(Choice11 *c) {
    const Times11 *before = &c->times[BEFORE11], *once = &c->times[ONCE11], *between = &c->times[BETWEEN11],
                  *more = &c->times[MORE11], *after = &c->times[AFTER11];
    const unsigned part = c->part;
    unsigned loser = c->other, single = 1;
    float slower;
    if (part == BETWEEN11) {
        slower = once->most / (before->most > between->most ? before->most : between->most) - 1;
        if (slower <= .1f) {
            start_part11(c, MORE11);
            return RESTS11;
        }
    } else {
        const float usual = less11(length11(between), length11(after)), now = length11(more);
        slower = now / usual - 1;
        single = 0;
        if (now < .97f * usual && usual11(more) < 1.1f * less11(usual11(between), usual11(after))) {
            loser = c->best;
            c->best = c->other;
            slower = usual / now - 1;
            single = slower > .1f;
            hurry_tries11(c, TRY_SOON11);
            c->ways[loser].wait = 0;
        }
    }
    uint32_t wait = 2 * c->ways[loser].wait;
    wait = wait < TRY_SOON11 ? TRY_SOON11 : wait < TRY_LATE11 ? wait : TRY_LATE11;
    // What the next try will cost. One that is much slower ends after a single use,
    // unless that one had little to draw.
    const float share = slower * (single ? 1 : 1 + TRY_USES11) * TRY_SHARE11;
    c->ways[loser].tried = c->uses;
    c->ways[loser].wait = share < wait ? wait : share < TRY_SLOW11 * wait ? (uint32_t)share : TRY_SLOW11 * wait;
    leave_try11(c);
    return (int)part;
}

// The time of a use, some uses later. Returns the last part of the try when it
// decides something.
static int time_use11(Choice11 *c, unsigned part, unsigned turn, uint64_t ticks) {
    if (!part || turn != c->turn || !ticks)
        return RESTS11;
    Times11 *t = &c->times[part];
    const float time = (float)ticks;
    t->least = t->count++ ? less11(t->least, time) : time;
    if (time > t->most) {
        t->second = t->most;
        t->most = time;
    } else if (time > t->second) {
        t->second = time;
    }
    if ((c->part != BETWEEN11 && c->part != AFTER11) || c->drawn < TRY_USES11)
        return RESTS11;
    for (unsigned i = BEFORE11; i <= c->part; ++i)
        if (c->times[i].count < part_uses11(i))
            return RESTS11;
    return judge_try11(c);
}
