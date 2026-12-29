#pragma once
// BLACK_SKIP12=ENTRY,ENTRY... leaves work of the game out in turns, to learn
// what it really costs. Marks around a program also count the waits that they
// add and miss what runs beside it. BLACK_TRIAL12 picks an entry like a shader
// of BLACK_SHADER_SWAP_DIR: 256 is the first one. An entry joins with + the
// first eight digits of PSOs, "colors" for the passes with three images or
// more, "depth" for those with none and "rest" for the others. After a - the
// draws stay but reach a single pixel. N* before a PSO runs its dispatches N
// times instead, for a device that is as busy as the test needs. "waits" leaves
// out the barriers between commands, which tells what all of them cost at most.
enum { SKIPS12 = 16, SKIP_WORK12 = 1, SKIP_PIXELS12 = 2 };
enum { SKIP_COLORS12 = 1, SKIP_DEPTH12 = 2, SKIP_REST12 = 4, SKIP_WAITS12 = 8 };

typedef struct {
    struct {
        uint32_t pso;
        unsigned times;
    } work[SKIPS12];
    unsigned count, passes;
    int how;
} Skip12;

static uint32_t skip_pso12; // Bound for the next draw or dispatch.

static Skip12 skips12[SKIPS12];

// Only the thread that records calls this and skipped12().
void black_skip12(const char *text) {
    memset(skips12, 0, sizeof(skips12));
    for (unsigned n = 1; text && *text && n < SKIPS12; ++n) {
        Skip12 *s = &skips12[n];
        s->how = *text == '-' ? SKIP_PIXELS12 : SKIP_WORK12;
        text += *text == '-';
        for (int more = 1; more; ) {
            const size_t size = strcspn(text, "+,");
            if (size == 6 && !memcmp(text, "colors", size))
                s->passes |= SKIP_COLORS12;
            else if (size == 5 && !memcmp(text, "depth", size))
                s->passes |= SKIP_DEPTH12;
            else if (size == 4 && !memcmp(text, "rest", size))
                s->passes |= SKIP_REST12;
            else if (size == 5 && !memcmp(text, "waits", size))
                s->passes |= SKIP_WAITS12;
            else if (s->count < SKIPS12) {
                const char *star = memchr(text, '*', size);
                s->work[s->count].times = star ? (unsigned)strtoul(text, NULL, 10) : 0;
                s->work[s->count++].pso = (uint32_t)strtoul(star ? star + 1 : text, NULL, 16);
            }
            text += size;
            more = *text == '+';
            text += *text != 0;
        }
    }
}

static const Skip12 *turn_skip12(void) {
    static int known;
    if (!known) {
        known = 1;
        const char *text = getenv("BLACK_SKIP12");
        if (text)
            black_skip12(text);
    }
    return &skips12[trial_swap12()];
}

// How often the turn runs the bound PSO, once unless an entry names it.
static unsigned times12(void) {
    const Skip12 *s = turn_skip12();
    for (unsigned i = 0; i < s->count; ++i)
        if (s->work[i].pso == skip_pso12)
            return s->work[i].times;
    return 1;
}

// What the turn leaves out of the next draw, or zero. Passes are SKIP_COLORS12
// and so on.
static int skipped12(unsigned pass) {
    const Skip12 *s = turn_skip12();
    return s->passes & pass || !times12() ? s->how : 0;
}

static int skips_waits12(void) { return turn_skip12()->passes & SKIP_WAITS12; }
