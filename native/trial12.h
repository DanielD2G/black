#pragma once
#include <stdatomic.h>
#include <stdint.h>

// Variants of BLACK_TRIAL12 that this side knows, see trial.rs. A set bit names
// something that is off.
enum { TRIAL_UNTILED12 = 32, TRIAL_ALL_UNTILED12 = 64, TRIAL_SAMPLES12 = 128, TRIAL_DEPTH_ONLY12 = 4096, TRIAL_PARTS12 = 131072, TRIAL_VIEWS12 = 262144,
       TRIAL_EQUAL11 = 256, TRIAL_SHARE12 = 2097152, TRIAL_MOVED12 = 4194304, TRIAL_BOUND12 = 8388608, TRIAL_DRAWN12 = 1073741824 };
// Those that no int holds: the thread for the driver, binding only what changed
// since the last draw, and settling images before a pass opens.
#define TRIAL_DRIVER12 (UINT64_C(1) << 38)
#define TRIAL_DELTA12 (UINT64_C(1) << 39)
#define TRIAL_SETTLE12 (UINT64_C(1) << 40)
#define TRIAL_STREAMS12 (UINT64_C(1) << 42)
#define TRIAL_FORWARD12 (UINT64_C(1) << 45)
#define TRIAL_LIMIT12 (UINT64_C(1) << 46)
#define TRIAL_STAGE12 (UINT64_C(1) << 49)
#define TRIAL_GRID12 (UINT64_C(1) << 55)
#define TRIAL_PUSH12 (UINT64_C(1) << 57)
#define TRIAL_LATE_COLORS12 (UINT64_C(1) << 58)
#define TRIAL_PAGES12 (UINT64_C(1) << 59)
#define TRIAL_INDEX_OFFSET12 (UINT64_C(1) << 61)
static _Atomic uint64_t trial_mask12;

void black_trial12(uint64_t mask) { atomic_store_explicit(&trial_mask12, mask, memory_order_relaxed); }

static inline int trial_off12(uint64_t feature) {
    return (atomic_load_explicit(&trial_mask12, memory_order_relaxed) & feature) != 0;
}

// See BLACK_SHADER_SWAP_DIR. Zero is the game's own shader.
static inline unsigned trial_swap12(void) {
    return atomic_load_explicit(&trial_mask12, memory_order_relaxed) >> 8 & 15;
}

// Another BLACK_COMMAND_POOL, counted from one. Zero leaves that switch alone.
static inline unsigned trial_pool12(void) {
    return atomic_load_explicit(&trial_mask12, memory_order_relaxed) >> 32 & 7;
}
