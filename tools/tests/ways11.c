// Tests what native/ways11.h remembers of the passes of a frame, and which way it
// chooses for them, with a GPU that takes the time that each test says.
// test_ways11.py compiles and runs it.
#include <stdio.h>
#include "../../native/ways11.h"

static int failures;
#define CHECK(x) ((x) ? (void)0 : (void)(printf("%s:%d: %s\n", __FILE__, __LINE__, #x), ++failures))

static Passes11 all;
static const struct { _Alignas(16) char handle; } images[2048];
enum { DEPTH = 1 << 8, COLOR = 1 };

static Pass11 *open_pass(uint64_t batch, unsigned fb, uint32_t clears, int seeded, int keep) {
    const PassKey11 key = name_pass11(&all, batch, &images[fb], clears, seeded);
    Pass11 *p = find_pass11(&all, &key, batch);
    return p || !keep ? p : keep_pass11(&all, &key, batch);
}

// A scene and what is added to it later are passes on the same images. The first
// run of the scene is worth it and those of the others are not.
static void test_shared_images(void) {
    memset(&all, 0, sizeof(all));
    for (uint64_t batch = 1; batch < 100; ++batch) {
        // One that comes now and then, in front of the scene.
        if (batch % 7 == 3)
            judge_run11(open_pass(batch, 5, 0, 0, 1), 0, 0);
        Pass11 *scene = open_pass(batch, 5, COLOR | DEPTH, 0, 1);
        CHECK(run_worth11(scene, 0) == (batch == 1 ? -1 : 1));
        CHECK(run_worth11(scene, 1) == -1);
        judge_run11(scene, 0, 1);
        for (unsigned i = 0; i < 1 + batch % 3; ++i)
            judge_run11(open_pass(batch, 5, 0, 0, 1), 0, 0);
    }
}

// What they clear and their order tell two passes apart, and so does whether
// they start from another depth.
static void test_names(void) {
    memset(&all, 0, sizeof(all));
    for (uint64_t batch = 1; batch < 4; ++batch) {
        Pass11 *seen[6];
        for (unsigned i = 0; i < 3; ++i)
            seen[i] = open_pass(batch, 1, DEPTH, 0, 1);
        seen[3] = open_pass(batch, 1, COLOR, 0, 1);
        seen[4] = open_pass(batch, 2, DEPTH, 0, 1);
        seen[5] = open_pass(batch, 2, DEPTH, 1, 1);
        for (unsigned i = 0; i < 6; ++i) {
            for (unsigned j = 0; j < i; ++j)
                CHECK(seen[i] != seen[j]);
            CHECK(run_worth11(seen[i], i) == (batch == 1 ? -1 : (int)(i & 1)));
            judge_run11(seen[i], i, i & 1);
            judge_run11(seen[i], LONG_RUNS11, 1);
        }
    }
    CHECK(open_pass(4, 1, DEPTH, 0, 0) && !open_pass(5, 1, DEPTH, 1, 0) && !open_pass(6, 1, COLOR | DEPTH, 0, 0));
}

// A small memory tells the first passes on the same images apart, and has one name
// for all that come after those.
static void test_short_names(void) {
    memset(&all, 0, sizeof(all));
    PassKey11 names[3 * FEW11];
    for (unsigned i = 0; i < 3 * FEW11; ++i) {
        names[i] = short_name11(name_pass11(&all, 1, &images[1], DEPTH, i & 1));
        for (unsigned j = 0; j < i; ++j)
            CHECK(!memcmp(&names[i], &names[j], sizeof(*names)) == (j >= FEW11));
    }
    const PassKey11 other = short_name11(name_pass11(&all, 1, &images[1], COLOR | DEPTH, 0));
    CHECK(memcmp(&other, &names[0], sizeof(other)));
}

// The first passes that come keep their places, even with too many of them. When
// they go away, others take them.
static void test_places(void) {
    enum { FRAMES = 60 };
    for (unsigned many = 32; many <= 2 * PASSES11; many *= 2) {
        memset(&all, 0, sizeof(all));
        Pass11 *first[2 * PASSES11];
        unsigned kept = 0;
        for (uint64_t batch = 1; batch < FRAMES; ++batch)
            for (unsigned i = 0; i < many; ++i) {
                // Half of them on the same images.
                Pass11 *p = open_pass(batch, i & 1 ? 0 : i, DEPTH, 0, 1);
                if (batch == 1)
                    first[i] = p, kept += p != NULL;
                CHECK(p == first[i]);
                if (p && batch > 1)
                    CHECK(run_worth11(p, 0) == (int)(i / 2 & 1));
                if (p)
                    judge_run11(p, 0, i / 2 & 1);
            }
        CHECK(many > PASSES11 / 4 ? kept > PASSES11 / 4 : kept == many);
        for (unsigned i = 0; i < many; ++i) {
            Pass11 *p = open_pass(FRAMES + PASS_AWAY11, i, COLOR, 0, 1);
            CHECK(!p || run_worth11(p, 0) < 0);
            CHECK(p || i > PASSES11 / 4);
        }
    }
}

// More images in one batch than those that can be counted.
static void test_crowd(void) {
    memset(&all, 0, sizeof(all));
    for (uint64_t batch = 1; batch < 3; ++batch)
        for (unsigned i = 0; i < 3 * OPENS11; ++i) {
            const PassKey11 key = name_pass11(&all, batch, &images[i], 0, 0);
            CHECK(key.fb == &images[i] && !key.nth);
        }
    const PassKey11 key = name_pass11(&all, 3, &images[7], 0, 0);
    CHECK(!key.nth && name_pass11(&all, 3, &images[7], 0, 0).nth == 1);
}

// A pass of a made-up game. `ticks` is what it takes in each way in this frame.
typedef struct {
    unsigned fb, offers, draws;
    int seeds;
    float ticks[WAYS11];
} Use;

enum { LATE = 3, FLIGHT = 64, USUAL = DEPTH_FIRST11 };
static struct {
    uint64_t batch;
    struct { Pass11 *pass; unsigned part, turn; uint64_t ticks; } flight[LATE][FLIGHT];
    unsigned flying[LATE];
    int lost; // The times never arrive.
    int busy; // No clock is free.
    double spent, least; // By all passes until now, and what the best ways would have.
    unsigned others; // The uses of this frame that tried something else.
    int trying; // The last use was one of them.
} game;

static void start_game(void) {
    memset(&all, 0, sizeof(all));
    memset(&game, 0, sizeof(game));
}

// What end_trial11 and the draws of the pass make of the way that was asked for.
static unsigned draw_way(const Use *u, unsigned way) { return way & u->offers; }

static unsigned play_pass(const Use *u) {
    const unsigned at = game.batch % LATE;
    const PassKey11 key = name_pass11(&all, game.batch, &images[u->fb], DEPTH, u->seeds);
    Pass11 *p = find_pass11(&all, &key, game.batch);
    unsigned part;
    const unsigned way = choose_way11(&all, p, game.batch, USUAL | (u->seeds ? SEEDED11 : 0), p && !game.busy && game.flying[at] < FLIGHT, &part);
    CHECK(sound_way11(way));
    CHECK(!part || p->choice.other != p->choice.best);
    const unsigned drawn = draw_way(u, way);
    float least = u->ticks[0];
    for (unsigned i = 1; i < WAYS11; ++i)
        if (sound_way11(i) && !(i & ~u->offers) && u->ticks[i] < least)
            least = u->ticks[i];
    game.spent += u->ticks[drawn];
    game.least += least;
    game.trying = tries_other11(part);
    game.others += game.trying;
    if (!p && u->offers)
        p = keep_pass11(&all, &key, game.batch);
    const unsigned turn = p ? p->choice.turn : 0;
    if (p && end_use11(&p->choice, part, way, drawn, u->offers, u->draws) && !game.lost) {
        const unsigned n = game.flying[at]++;
        game.flight[at][n].pass = p;
        game.flight[at][n].part = part;
        game.flight[at][n].turn = turn;
        game.flight[at][n].ticks = (uint64_t)u->ticks[drawn];
    }
    return drawn;
}

// The times of a frame are known when the GPU is done with it.
static void next_frame(void) {
    const unsigned at = ++game.batch % LATE;
    for (unsigned i = 0; i < game.flying[at]; ++i)
        time_use11(&game.flight[at][i].pass->choice, game.flight[at][i].part, game.flight[at][i].turn, game.flight[at][i].ticks);
    game.flying[at] = 0;
    game.others = 0;
}

static uint32_t random_state;
static uint32_t next(uint32_t below) {
    random_state = random_state * 1664525 + 1013904223;
    return (random_state >> 8) % below;
}

// What is on the screen moves, so a pass takes up to `percent` more or less than in
// another frame, whichever way it takes.
static float noise(unsigned percent) { return 1 + (float)((int)next(2 * percent * 10 + 1) - (int)percent * 10) / 1000; }

// Whatever each way takes, the pass ends in the best one, or in one as good.
static void test_best(void) {
    for (uint32_t seed = 1; seed <= 300; ++seed) {
        random_state = seed;
        start_game();
        Use u = {.offers = 1 + next(7), .draws = 100};
        float base[WAYS11], least = 1e9f;
        u.seeds = (u.offers & SEEDED11) != 0;
        for (unsigned way = 0; way < WAYS11; ++way) {
            base[way] = 10000 + (float)next(6000);
            if (!(way & ~u.offers) && sound_way11(way))
                least = less11(least, base[way]);
        }
        unsigned wrong = 0;
        for (unsigned frame = 0; frame < 4000; ++frame) {
            next_frame();
            const float now = noise(3);
            for (unsigned way = 0; way < WAYS11; ++way)
                u.ticks[way] = base[way] * now;
            const unsigned way = play_pass(&u);
            wrong += frame >= 1000 && !game.trying && base[way] > least * 1.06f;
        }
        CHECK(!wrong);
    }
}

// The passes of a room, in microseconds, measured on an Adreno 840 with tiles and
// without them. The big one takes `late` times as long without its depth first.
static const float room[7][2] = {{227, 181}, {181, 131}, {821, 946}, {4443, 4256}, {345, 233}, {167, 163}, {715, 561}};
static unsigned play_room(float late, unsigned draws) {
    unsigned big = 0;
    int trying = 0;
    for (unsigned i = 0; i < 7; ++i) {
        const int heavy = i == 3;
        const float now = noise(3) * 100;
        Use u = {.fb = i, .offers = UNTILED11 | (heavy ? DEPTH_FIRST11 : 0), .draws = heavy ? draws : 20};
        for (unsigned way = 0; way < WAYS11; ++way)
            u.ticks[way] = room[i][way / UNTILED11 & 1] * (heavy && !(way & DEPTH_FIRST11) ? late : 1) * now;
        const unsigned way = play_pass(&u);
        if (heavy)
            big = way, trying = game.trying;
    }
    game.trying = trying;
    return big;
}

// Trying the other ways costs less than 0.02 ms a frame, and no frame has two of
// them. The slowest ones are not drawn twice in a row.
static void test_cost(void) {
    start_game();
    random_state = 1;
    unsigned slow = 0;
    for (unsigned frame = 0; frame < 20000; ++frame) {
        next_frame();
        if (frame == 600)
            game.spent = game.least = 0;
        const int now = !(play_room(2, 330) & DEPTH_FIRST11);
        CHECK(game.others <= 1);
        CHECK(!slow || !now || frame > slow + 8);
        slow = now ? frame : slow;
    }
    CHECK(game.spent - game.least < 19400 * 20.f * 100);
}

// The scene turns into one where the depth first does not pay, and back. It is
// noticed, and sooner when the scene has another number of draws.
static void test_change(void) {
    for (unsigned more = 0; more < 2; ++more) {
        const unsigned settled = more ? 800 : 1500;
        start_game();
        random_state = 1;
        for (unsigned turn = 0; turn < 10; ++turn) {
            unsigned wrong = 0;
            for (unsigned frame = 0; frame < 5000; ++frame) {
                next_frame();
                const unsigned way = play_room(turn & 1 ? .8f : 2, more && turn & 1 ? 500 : 330);
                wrong += frame > settled && !game.trying && (way & DEPTH_FIRST11) == (turn & 1);
            }
            CHECK(!wrong);
        }
    }
}

// Many games update something every few frames, so what a pass draws takes turns.
// One frame of each period is heavy. The best way is better in all frames, only in
// that one, or only in the others.
static void test_periods(void) {
    static const float light[6][2] = {{10, 10.8f}, {10.8f, 10}, {10.4f, 10}, {10, 10.4f}, {10, 14}, {14, 10}};
    static const float heavy[6][2] = {{40, 43.2f}, {43.2f, 40}, {40, 60}, {60, 40}, {40, 40}, {40, 40}};
    for (unsigned period = 2; period <= TRY_USES11; ++period)
        for (unsigned phase = 0; phase < period; ++phase)
            for (unsigned kind = 0; kind < 6; ++kind) {
                start_game();
                random_state = 1;
                unsigned wrong = 0;
                for (unsigned frame = 0; frame < 6000; ++frame) {
                    next_frame();
                    const float *ticks = frame % period == phase ? heavy[kind] : light[kind], now = noise(2) * 1000;
                    const Use u = {.offers = UNTILED11, .draws = 20, .ticks = {ticks[0] * now, 0, ticks[1] * now}};
                    wrong += (play_pass(&u) != 0) != (kind & 1) && !game.trying && frame >= 1000;
                }
                CHECK(!wrong);
            }
}

// The heavy frame comes less often than what a try can see. Whether its uses in the
// other way meet one is luck, so a pass may take the slower way for a while. That has
// to be rare over many passes.
static void test_rare(void) {
    enum { PASSES = 280, FRAMES = 30000 };
    static const unsigned periods[] = {9, 12, 16, 21, 28, 40, 60};
    double over = 0;
    for (unsigned i = 0; i < PASSES; ++i) {
        const unsigned period = periods[i % 7], best = i / 7 % 2, random = i / 14 % 2;
        start_game();
        random_state = i;
        for (unsigned frame = 0; frame < FRAMES; ++frame) {
            next_frame();
            const int heavy = random ? !next(period) : (frame + i) % period == 0;
            const float now = noise(2) * (heavy ? 10000 : 1000);
            const Use u = {.offers = UNTILED11, .draws = 20, .ticks = {(best ? 12 : 10) * now, 0, (best ? 10 : 12) * now}};
            play_pass(&u);
        }
        over += game.spent / game.least - 1;
    }
    CHECK(over < .015 * PASSES);
}

// One try with these times, in the order of its parts. Those of `heavy` have one use
// that takes ten times as long. Returns the best way and how many uses had to take
// the other one.
static unsigned try_once(const uint32_t ticks[PARTS11], unsigned heavy, unsigned *others) {
    Choice11 c = {0};
    unsigned turn;
    *others = 0;
    end_use11(&c, RESTS11, 0, 0, UNTILED11, 20);
    do {
        unsigned part;
        const unsigned way = next_way11(&c, 1, 1, &part);
        turn = c.turn;
        *others += way != 0;
        if (end_use11(&c, part, way, way, UNTILED11, 20))
            time_use11(&c, part, turn, ticks[part] * (heavy >> part & 1 ? 10 : 1));
        heavy &= ~(1u << part);
    } while (c.turn == turn);
    return c.best;
}

// The other way has to win both against what came before and what came after.
static void test_rule(void) {
    enum { AROUND = 1 << BETWEEN11 | 1 << AFTER11, ALL = AROUND | 1 << MORE11 };
    static const struct { uint32_t ticks[PARTS11]; unsigned best, others, heavy; } tries[] = {
        {{0, 1000, 900, 1000, 900, 1000}, UNTILED11, 9, 0},
        {{0, 1000, 990, 1000, 980, 1000}, 0, 9, 0},
        {{0, 1000, 1000, 1000, 1000, 1000}, 0, 9, 0},
        {{0, 1000, 1090, 1000, 1090, 1000}, 0, 9, 0},
        {{0, 1000, 1110, 1000, 0, 0}, 0, 1, 0},
        // The scene gets lighter, or heavier.
        {{0, 1200, 1080, 1100, 1000, 1000}, 0, 9, 0},
        {{0, 900, 960, 1000, 1000, 1200}, 0, 9, 0},
        // Something heavy comes in some of the eights.
        {{0, 1000, 1050, 1000, 1150, 1000}, 0, 9, AROUND},
        {{0, 1000, 900, 1000, 900, 1000}, UNTILED11, 9, AROUND},
        {{0, 1000, 900, 1000, 900, 1000}, UNTILED11, 9, ALL},
        {{0, 1000, 900, 1000, 900, 1000}, 0, 9, 1 << MORE11},
        {{0, 1000, 1050, 1000, 1050, 1000}, 0, 9, ALL},
    };
    for (unsigned i = 0; i < sizeof(tries) / sizeof(*tries); ++i) {
        unsigned others;
        CHECK(try_once(tries[i].ticks, tries[i].heavy, &others) == tries[i].best);
        CHECK(others == tries[i].others);
    }
}

// What is kept of eight uses does not depend on their order.
static void test_order(void) {
    static const uint32_t orders[][3] = {{100, 200, 300}, {100, 300, 200}, {200, 100, 300},
                                         {200, 300, 100}, {300, 100, 200}, {300, 200, 100}};
    for (unsigned i = 0; i < sizeof(orders) / sizeof(*orders); ++i) {
        Choice11 c = {.part = MORE11};
        for (unsigned j = 0; j < 3; ++j)
            CHECK(!time_use11(&c, MORE11, 0, orders[i][j]));
        const Times11 *t = &c.times[MORE11];
        CHECK(t->least == 100 && t->second == 200 && t->most == 300 && t->count == 3);
    }
}

// More passes than the table of the first version had.
static void test_many(void) {
    enum { MANY = 100, FRAMES = 6000 };
    start_game();
    random_state = 1;
    unsigned wrong = 0;
    for (unsigned frame = 0; frame < FRAMES; ++frame) {
        next_frame();
        for (unsigned i = 0; i < MANY; ++i) {
            const float now = noise(3) * 1000;
            const Use u = {.fb = i, .offers = UNTILED11, .draws = 20, .ticks = {10 * now, 0, (i % 3 ? 8 : 12) * now}};
            wrong += (play_pass(&u) != 0) != (i % 3 != 0) && !game.trying && frame >= 3000;
        }
        CHECK(game.others <= 1);
    }
    CHECK(!wrong);
}

// Now and then a pass does not offer one of its ways, or takes another than it was
// asked to. That starts nothing over, and the best way is still found.
static void test_offers(void) {
    for (unsigned step = 2; step < 6; ++step)
        for (unsigned best = 0; best < 2; ++best) {
            start_game();
            random_state = 1;
            unsigned wrong = 0;
            for (unsigned frame = 0; frame < 20000; ++frame) {
                next_frame();
                if (frame == 2000)
                    game.spent = game.least = 0;
                const float now = noise(3) * 10000;
                Use u = {.offers = UNTILED11 | (frame % step ? DEPTH_FIRST11 : 0), .draws = 100};
                for (unsigned way = 0; way < WAYS11; ++way)
                    u.ticks[way] = ((way & DEPTH_FIRST11) != 0) == best ? now : 1.5f * now;
                const unsigned way = play_pass(&u);
                wrong += frame % step && frame >= 2000 && !game.trying && (way & DEPTH_FIRST11) != best;
            }
            CHECK(!wrong);
            CHECK(game.spent - game.least < game.least / 500);
        }
}

// The depth of another pass takes the place of its own.
static void test_seed(void) {
    for (unsigned best = 0; best < 2; ++best) {
        start_game();
        random_state = 1;
        unsigned wrong = 0, seeded = 0;
        for (unsigned frame = 0; frame < 4000; ++frame) {
            next_frame();
            Use u = {.offers = SEEDED11 | DEPTH_FIRST11 | UNTILED11, .draws = 800, .seeds = 1,
                     .ticks = {60000, 37000, 60000, 39000, 33000, 0, 35000, 0}};
            if (!best)
                u.ticks[SEEDED11] = 41000, u.ticks[SEEDED11 | UNTILED11] = 43000;
            const unsigned way = play_pass(&u);
            seeded += way == SEEDED11;
            wrong += frame >= 1000 && !game.trying && way != (best ? SEEDED11 : DEPTH_FIRST11);
        }
        CHECK(!wrong && seeded);
    }
}

static Choice11 *only_choice(void) {
    const PassKey11 key = {.fb = &images[0], .clears = DEPTH};
    return &find_pass11(&all, &key, game.batch)->choice;
}

static unsigned try_pass(float first, float untiled) {
    const Use u = {.offers = UNTILED11, .draws = 20, .ticks = {first, 0, untiled}};
    next_frame();
    return play_pass(&u);
}

static void repeat_pass(const Use *u, unsigned times) {
    while (times--) {
        next_frame();
        play_pass(u);
    }
}

// Ways that lost again and again are tried soon when the pass draws much more than
// before, and when another one becomes the best. That can be because the pass has
// stopped offering a way, and then the others are what counts.
static void test_hurry(void) {
    start_game();
    Use u = {.offers = UNTILED11 | DEPTH_FIRST11 | SEEDED11, .draws = 20, .ticks = {15000, 12000, 14000, 10000, 13000, 0, 11000}};
    for (unsigned draws = 20; draws <= 2000; draws *= 10) {
        repeat_pass(&u, 6000);
        const Choice11 *c = only_choice();
        CHECK(c->best == (DEPTH_FIRST11 | UNTILED11) && c->ways[UNTILED11].wait >= TRY_LATE11 && c->ways[0].wait >= TRY_LATE11);
        u.draws = draws * 10;
        repeat_pass(&u, 1);
        CHECK(c->ways[UNTILED11].wait == TRY_SOON11 && c->ways[0].wait == TRY_SOON11);
    }
    repeat_pass(&u, 6000);
    const Choice11 *c = only_choice();
    u.offers = UNTILED11 | SEEDED11;
    u.ticks[UNTILED11] = 16000;
    for (unsigned i = 0; i < 3000 && !(c->best & SEEDED11); ++i)
        repeat_pass(&u, 1);
    CHECK(c->best & SEEDED11 && c->ways[0].wait == TRY_SOON11);
}

// Once, something else holds the GPU while the pass tries another way. The next try
// tells, and it does not wait for minutes.
static void test_hiccup(void) {
    for (unsigned longer = 2; longer <= 200000; longer *= 10) {
        start_game();
        const Use usual = {.offers = UNTILED11, .draws = 20, .ticks = {10000, 0, 8000}};
        Use held = usual;
        held.ticks[UNTILED11] *= (float)longer;
        unsigned frame = 0;
        while (repeat_pass(&held, 1), !game.trying)
            CHECK(++frame < 100);
        repeat_pass(&usual, 100);
        CHECK(!only_choice()->best && only_choice()->ways[UNTILED11].wait >= TRY_SOON11);
        repeat_pass(&usual, TRY_SLOW11 * TRY_SOON11);
        CHECK(only_choice()->best == UNTILED11);
    }
}

// When a time never comes the pass goes on, and tries again later.
static void test_lost(void) {
    start_game();
    game.lost = 1;
    unsigned others = 0;
    for (unsigned i = 0; i < 10000; ++i)
        others += try_pass(10000, 8000) != 0;
    CHECK(others > 10 && others < 100);
    CHECK(!only_choice()->best);
    game.lost = 0;
    for (unsigned i = 0; i < 600; ++i)
        try_pass(10000, 8000);
    CHECK(only_choice()->best == UNTILED11);
}

// Uses without a clock begin no try. What the pass offers may change until one can
// be measured, and that costs no wait.
static void test_busy(void) {
    start_game();
    game.busy = 1;
    Use u = {.offers = UNTILED11, .draws = 20, .ticks = {10000, 0, 8000}};
    repeat_pass(&u, 100);
    CHECK(!only_choice()->part);
    u.offers = 0;
    repeat_pass(&u, TRY_MISSES11);
    CHECK(!only_choice()->offers && !only_choice()->ways[UNTILED11].wait);
    game.busy = 0;
    u.offers = UNTILED11;
    repeat_pass(&u, 60);
    CHECK(only_choice()->best == UNTILED11);
}

// A time that arrives when its try is over says nothing about the next one.
static void test_old_times(void) {
    start_game();
    for (unsigned i = 0; i < 4; ++i)
        try_pass(10000, 8000);
    Choice11 *c = only_choice();
    CHECK(c->part == BEFORE11);
    const unsigned turn = c->turn;
    leave_try11(c);
    CHECK(!time_use11(c, BEFORE11, turn, 1));
    for (unsigned i = 0; i < 6; ++i)
        try_pass(10000, 8000);
    CHECK(c->part == BEFORE11);
    const unsigned count = c->times[BEFORE11].count;
    CHECK(count);
    CHECK(!time_use11(c, BEFORE11, turn, 1) && c->times[BEFORE11].count == count);
    CHECK(!time_use11(c, RESTS11, c->turn, 1) && !time_use11(c, BEFORE11, c->turn, 0));
    CHECK(c->times[BEFORE11].count == count);
    // Nor about another pass that took its place.
    unsigned replaced = 0;
    for (unsigned i = 0; i < 4 * PASSES11 && !replaced; ++i) {
        const uint8_t before = c->turn;
        const PassKey11 key = {.fb = &images[i], .clears = COLOR};
        Pass11 *p = keep_pass11(&all, &key, game.batch + PASS_AWAY11);
        replaced = p && &p->choice == c;
        CHECK(!replaced || c->turn != before);
    }
    CHECK(replaced);
}

// The tiles are left to the driver until the pass is measured. One that comes back
// after a while tries the other ways at once.
static void test_away(void) {
    start_game();
    for (unsigned i = 0; i < 9; ++i)
        CHECK(!try_pass(10000, 12000));
    for (unsigned i = 0; i < 100; ++i)
        try_pass(10000, 12000);
    CHECK(!only_choice()->part);
    for (unsigned i = 0; i < 30; ++i)
        CHECK(!try_pass(10000, 12000));
    game.batch += TRY_AWAY11 + 1;
    unsigned others = 0;
    for (unsigned i = 0; i < 12; ++i)
        others += try_pass(10000, 12000) != 0;
    CHECK(others == 1);
}

int main(void) {
    test_shared_images();
    test_names();
    test_short_names();
    test_places();
    test_crowd();
    test_best();
    test_cost();
    test_change();
    test_periods();
    test_rare();
    test_rule();
    test_order();
    test_many();
    test_offers();
    test_seed();
    test_hurry();
    test_hiccup();
    test_lost();
    test_busy();
    test_old_times();
    test_away();
    return failures != 0;
}
