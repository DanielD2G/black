#pragma once
// BLACK_SKIP12=ENTRY,ENTRY... leaves work of the game out in turns, to learn
// what it really costs. Marks around a program also count the waits that they
// add and miss what runs beside it. BLACK_TRIAL12 picks an entry like a shader
// of BLACK_SHADER_SWAP_DIR: 256 is the first one. An entry joins with + the
// first eight digits of PSOs, "colors" for the passes with three images or
// more, "depth" for those with none and "rest" for the others. After a - the
// draws stay but reach a single pixel.
enum { SKIPS12 = 16, SKIP_WORK12 = 1, SKIP_PIXELS12 = 2 };
enum { SKIP_COLORS12 = 1, SKIP_DEPTH12 = 2, SKIP_REST12 = 4 };

typedef struct {
    uint32_t psos[SKIPS12];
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
            else if (s->count < SKIPS12)
                s->psos[s->count++] = (uint32_t)strtoul(text, NULL, 16);
            text += size;
            more = *text == '+';
            text += *text != 0;
        }
    }
}

// What the turn leaves out of the next draw or dispatch, or zero. Passes are
// SKIP_COLORS12 and so on, zero for a dispatch.
static int skipped12(unsigned pass) {
    static int known;
    if (!known) {
        known = 1;
        const char *text = getenv("BLACK_SKIP12");
        if (text)
            black_skip12(text);
    }
    const Skip12 *s = &skips12[trial_swap12()];
    if (s->passes & pass)
        return s->how;
    for (unsigned i = 0; i < s->count; ++i)
        if (s->psos[i] == skip_pso12)
            return s->how;
    return 0;
}
