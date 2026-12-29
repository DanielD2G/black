// Tests how native/tuner12.h chooses between tiles and none for the passes of
// Direct3D 12, with a GPU that takes the time that each test says.
// test_tuner12.py compiles and runs it.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// What it uses of Vulkan and of the rest of the native side.
typedef int VkResult, VkFormat;
typedef struct VkDevice_T *VkDevice;
typedef struct VkQueryPool_T *VkQueryPool;
typedef struct VkCommandBuffer_T *VkCommandBuffer;
typedef struct VkImageView_T *VkImageView;
typedef struct { uint32_t width, height; } VkExtent2D;
typedef struct { int sType, queryType; uint32_t queryCount; } VkQueryPoolCreateInfo;
#define VK_NULL_HANDLE NULL
enum { VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO, VK_QUERY_TYPE_TIMESTAMP, VK_QUERY_RESULT_64_BIT,
       VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT, TRIAL_UNTILED12 = 32, TRIAL_ALL_UNTILED12 = 64 };
typedef struct { uint32_t count; VkFormat formats[8], depth; } TileLayout;
typedef struct { TileLayout layout; VkImageView colors[8], depth; } TileTargets;
typedef struct {
    VkDevice device;
    VkCommandBuffer cmd;
    struct Draw { struct Tuner12 *tuner12; struct { VkExtent2D extent; } area; } *draw;
    struct { int adreno; struct { uint32_t draws; } load; } tiles;
    struct { int enabled; } stats;
    uint64_t tick_hz, tick_mask, batch, frames;
    int geometry12, secondary12;
} Gpu;

enum { FLIGHT = 2, QUERIES = 128 };
static uint32_t trial;
static uint64_t clocks[QUERIES];
static double clock_now;
static int no_pool, no_times;
static unsigned stamps;
static int trial_off12(uint32_t mask) { return (trial & mask) != 0; }
static int in_flight(const Gpu *g, uint64_t batch) { return batch && batch + FLIGHT > g->batch; }
static VkResult vkCreateQueryPool(VkDevice d, const VkQueryPoolCreateInfo *info, const void *a, VkQueryPool *pool) {
    (void)d, (void)a;
    *pool = (VkQueryPool)clocks;
    return no_pool || info->queryCount > QUERIES;
}
static void vkDestroyQueryPool(VkDevice d, VkQueryPool pool, const void *a) { (void)d, (void)pool, (void)a; }
static VkResult vkGetQueryPoolResults(VkDevice d, VkQueryPool pool, uint32_t first, uint32_t count, size_t size,
                                      void *out, uint64_t stride, uint32_t flags) {
    (void)d, (void)pool, (void)count, (void)stride, (void)flags;
    memcpy(out, clocks + first, size);
    return no_times;
}
static void vkCmdResetQueryPool(VkCommandBuffer c, VkQueryPool pool, uint32_t first, uint32_t count) {
    (void)c, (void)pool;
    memset(clocks + first, 0, count * sizeof(*clocks));
}
static void vkCmdWriteTimestamp(VkCommandBuffer c, int stage, VkQueryPool pool, uint32_t at) {
    (void)c, (void)stage, (void)pool;
    clocks[at] = (uint64_t)clock_now;
    ++stamps;
}
#include "../../native/tuner12.h"

static int failures;
#define CHECK(x) ((x) ? (void)0 : (void)(printf("%s:%d: %s\n", __FILE__, __LINE__, #x), ++failures))

static struct Draw draw;
static Gpu gpu = {.draw = &draw, .tiles = {.adreno = 1}, .geometry12 = 1, .tick_hz = 1000000000, .tick_mask = UINT64_MAX};
static int refuses; // The driver has no pipeline for the empty draw.
// What all passes took, what each would have in its best way, and all of them directly.
static double least, direct_only;
static uint64_t others; // Passes that were not drawn in the best way.

static void start(void) {
    free_tuner12(&gpu);
    draw.tuner12 = NULL;
    gpu.batch = 1;
    gpu.frames = others = trial = 0;
    clock_now = least = direct_only = 0;
    no_pool = no_times = refuses = stamps = 0;
    srand(1);
}

static void present(void) {
    ++gpu.batch;
    ++gpu.frames;
}

static double noise(double part) { return 1 + part * (2.0 * rand() / RAND_MAX - 1); }

// What start_tiles12 and end_draw do. Returns whether the pass was drawn directly.
static int pass(uint64_t image, uint32_t width, uint32_t draws, double direct, double tiles) {
    const TileTargets targets = {.layout = {.count = 1, .formats = {37}}, .colors = {(VkImageView)(uintptr_t)image}};
    const double now = noise(.03);
    draw.area.extent = (VkExtent2D){width, width / 2};
    gpu.tiles.load.draws = 0;
    open_tuner12(&gpu, &targets, 0, 0);
    gpu.tiles.load.draws = draws;
    choose_tuner12(&gpu);
    const int asked = draws > 1 && !(trial & TRIAL_UNTILED12) && !leaves_to_driver12(&gpu), way = asked && !refuses;
    if (asked && draw.tuner12)
        *(way ? &draw.tuner12->drawn : &draw.tuner12->refused) = 1;
    // The driver uses no tiles for a single draw.
    if (draws < 2)
        tiles = direct;
    clock_now += (way ? direct : tiles) * now;
    direct_only += direct * now;
    least += (direct < tiles ? direct : tiles) * now;
    others += way ? tiles < direct : direct < tiles;
    close_tuner12(&gpu);
    return way;
}

// The passes of a big frame, in microseconds: their images, draws, and time without
// tiles and with them.
static const struct { int image, draws; float direct, tiles; } scene[] = {
    {1, 5, 22, 24}, {2, 44, 202, 222}, {2, 18, 135, 148}, {2, 4, 25, 27}, {2, 113, 1277, 1405}, {3, 3, 409, 360},
    {4, 65, 810, 1215}, {4, 4, 2096, 2725}, {4, 4, 169, 540}, {4, 4, 108, 345}, {4, 4, 99, 316}, {4, 4, 98, 312},
    {4, 4, 72, 230}, {4, 4, 48, 153}, {4, 66, 1370, 1781}, {4, 138, 3493, 4541}, {4, 54, 1198, 1557}, {5, 1, 798, 798},
    {4, 50, 102, 325}, {6, 8, 621, 547}, {6, 189, 1353, 1191}, {7, 8, 93, 139}, {8, 118, 1394, 1227}, {6, 295, 1626, 1431},
    {9, 24, 1298, 1947}, {10, 20, 559, 615}, {9, 10, 129, 194}, {11, 21, 130, 196}, {12, 1, 500, 500}, {13, 5, 60, 66},
};
enum { SCENE = sizeof(scene) / sizeof(*scene) };

static void play_scene(uint32_t width) {
    // The shadow maps do not change their size.
    const double area = (double)width * width / (1920. * 1920);
    for (unsigned i = 0; i < SCENE; ++i) {
        const int fixed = scene[i].tiles < scene[i].direct;
        const double scale = 1000 * (fixed ? 1 : area);
        pass((uint64_t)scene[i].image << 8 | (fixed ? 0 : width / 32), fixed ? 2048 : width, (uint32_t)scene[i].draws,
             scene[i].direct * scale, scene[i].tiles * scale);
    }
    present();
}

// Every pass finds its best way, and trying costs little.
static void test_scene(void) {
    start();
    for (unsigned frame = 0; frame < 6000; ++frame) {
        if (frame == 1000)
            clock_now = least = 0, others = 0;
        play_scene(1920);
    }
    CHECK(clock_now < least * 1.001);
    CHECK(others < 5000 * SCENE / 100);
}

// A game that keeps its frame rate with the size of its images.
static void test_sizes(void) {
    start();
    for (unsigned frame = 0; frame < 10000; ++frame) {
        if (frame == 2000)
            clock_now = least = direct_only = 0;
        const unsigned at = frame / 4 % 40;
        play_scene(1280 + 32 * (at < 20 ? at : 40 - at));
    }
    CHECK(clock_now < least * 1.003);
    CHECK(clock_now < direct_only);
}

// What a pass draws can come in turns, one for each frame. The way that is best for
// all of them together is the one that counts.
static void test_periods(void) {
    static const float load[8] = {620, 1350, 1390, 600, 900, 700, 1200, 1000};
    static const float tiles[] = {1.3f, 1.05f, .95f, .88f, .7f};
    for (unsigned k = 0; k < sizeof(tiles) / sizeof(*tiles); ++k)
        for (unsigned period = 1; period <= 8; ++period) {
            start();
            for (unsigned frame = 0; frame < 20000; ++frame) {
                const double direct = 1000 * load[frame % period];
                pass(1, 2048, 100, direct, direct * tiles[k]);
                present();
            }
            CHECK(clock_now < least * 1.003);
        }
}

// Each turn has another number of draws, and only one is faster in tiles. It finds
// that while the others rest, and nobody takes the time of a pass that needs none.
static void test_cycles(void) {
    static const uint32_t draws[8] = {7, 24, 41, 100, 200, 3, 12, 60};
    for (unsigned period = 2; period <= 8; ++period) {
        start();
        unsigned wrong = 0;
        for (unsigned frame = 0; frame < 4000; ++frame) {
            const unsigned at = frame % period;
            const int direct = pass(1, 2048, draws[at], 1000, at == 1 ? 800 : 3000);
            wrong += direct != (at != 1) && !tries_other11(draw.tuner12->part) && frame >= 40 * period;
            present();
        }
        CHECK(!wrong);
        CHECK(stamps < 1000);
    }
}

// A loading screen on the images that the game uses later. What it learned with
// three draws says nothing about a pass with fifty, nor about one with seven.
static void test_change(void) {
    static const uint32_t later[] = {53, 7, 4, 2};
    for (unsigned k = 0; k < sizeof(later) / sizeof(*later); ++k) {
        start();
        for (unsigned frame = 0; frame < 1000; ++frame) {
            const int direct = pass(1, 2144, 3, 200000, 150000);
            CHECK(frame < 100 || !direct || draw.tuner12->tried == draw.tuner12->frame);
            present();
        }
        for (unsigned frame = 0; frame < 9; ++frame) {
            CHECK(pass(1, 2144, later[k], 446000, 1948000));
            present();
        }
    }
}

// Now and then a pass is cut in two, and those after it move one place on.
static void test_cuts(void) {
    for (unsigned better = 0; better < 2; ++better) {
        start();
        for (unsigned frame = 0; frame < 20000; ++frame) {
            const unsigned cut = frame % 7 ? 9 : frame / 7 % 8;
            for (unsigned i = 0; i < 8; ++i) {
                const uint32_t draws = i < 6 ? 4 : 66;
                const double direct = i < 6 ? 100000 : 1370000, tiles = direct * (i < 6 ? 3 : better ? .9 : 1.3);
                if (i == cut)
                    pass(1, 1920, draws / 2, direct / 2, tiles / 2);
                pass(1, 1920, i == cut ? draws / 2 : draws, i == cut ? direct / 2 : direct, i == cut ? tiles / 2 : tiles);
            }
            present();
        }
        CHECK(clock_now < least * 1.005);
    }
}

// More passes than there are places. All of them are drawn, directly or measured.
static void test_crowd(void) {
    start();
    for (unsigned frame = 0; frame < 600; ++frame) {
        for (unsigned i = 0; i < 3 * TUNED12; ++i)
            pass(i, 512, 5, 1000, 1100);
        present();
    }
    CHECK(clock_now < least * 1.001);
    // Hundreds of passes on the same images.
    start();
    for (unsigned frame = 0; frame < 600; ++frame) {
        for (unsigned i = 0; i < 500; ++i)
            pass(1, 512, 5, 1000, 1100);
        present();
    }
    CHECK(clock_now < least * 1.001);
}

// Every pass finds its best way, however many a frame has. Before the last ones
// come those that are as good in both ways, which take nine frames for each try.
static void test_turns(void) {
    static const struct { unsigned passes, even; } games[] = {{240, 200}, {400, 0}};
    for (unsigned k = 0; k < sizeof(games) / sizeof(*games); ++k) {
        start();
        unsigned direct = 0;
        for (unsigned frame = 0; frame < 8000; ++frame) {
            for (unsigned i = 0; i < games[k].passes; ++i) {
                const int way = pass(i, 512, 5, 1000, i < games[k].even ? 1000 : 800);
                direct += way && i >= games[k].even && frame >= 7000 && !tries_other11(draw.tuner12->part);
            }
            present();
        }
        CHECK(!direct);
    }
}

// Without a pool, without times or without a pipeline for the empty draw, the
// passes go on and nothing is tried for ever.
static void test_failures(void) {
    for (unsigned what = 0; what < 3; ++what) {
        start();
        no_pool = what == 0, no_times = what == 1, refuses = what == 2;
        unsigned tiled = 0, timed = 0;
        for (unsigned frame = 0; frame < 5000; ++frame) {
            tiled += !pass(1, 1024, 20, 1000, 800);
            timed += draw.tuner12->part != RESTS11;
            present();
        }
        CHECK(what == 1 ? tiled > 5 && tiled < 50 : what == 0 ? !tiled : tiled == 5000);
        CHECK(what == 1 || !timed);
    }
}

// BLACK_TRIAL12 takes turns with the tuner. It goes on where it was.
static void test_trial(void) {
    start();
    for (unsigned frame = 0; frame < 6000; ++frame) {
        trial = frame / 60 % 3 == 1 ? TRIAL_UNTILED12 : frame / 60 % 3 == 2 ? TRIAL_ALL_UNTILED12 : 0;
        const int direct = pass(1, 1024, 20, 1000, 800);
        CHECK(trial != TRIAL_ALL_UNTILED12 || direct);
        CHECK(trial != TRIAL_UNTILED12 || !direct);
        if (!trial && frame > 2000)
            CHECK(!direct || draw.tuner12->tried == draw.tuner12->frame);
        present();
    }
}

int main(void) {
    test_scene();
    test_sizes();
    test_periods();
    test_cycles();
    test_change();
    test_cuts();
    test_crowd();
    test_turns();
    test_failures();
    test_trial();
    start();
    return failures != 0;
}
