#pragma once
#include "../native/frame_types.h"
#include <string.h>

// One writer (the activity under its lock), any number of read-only mappings.
// Publish the inactive copy last so readers never wait on a paused writer.
typedef struct {
    uint32_t generation;
    uint32_t samples[2][4];
} BlackInput;

// What the last word says. A game from before the second one takes any of them for a controller, so
// the display only sets it for one that has sent SCALER.
enum { BLACK_CONNECTED = 1, BLACK_REPLACES_SCALER = 2 };

static inline void black_input_write(BlackInput *input, uint32_t state, const BlackPad *pad) {
    uint32_t next = __atomic_load_n(&input->generation, __ATOMIC_RELAXED) + 1;
    uint32_t words[4] = {0, 0, 0, state};
    if (state & BLACK_CONNECTED)
        memcpy(words, pad, sizeof(*pad));
    // A reader that observes a reused cell must also observe the prior generation.
    __atomic_thread_fence(__ATOMIC_RELEASE);
    for (unsigned i = 0; i < 4; ++i)
        __atomic_store_n(&input->samples[next & 1][i], words[i], __ATOMIC_RELAXED);
    __atomic_store_n(&input->generation, next, __ATOMIC_RELEASE);
}

static inline uint32_t black_input_state(const BlackInput *input, BlackPad *pad) {
    uint32_t words[4], generation;
    do {
        generation = __atomic_load_n(&input->generation, __ATOMIC_ACQUIRE);
        for (unsigned i = 0; i < 4; ++i)
            words[i] = __atomic_load_n(&input->samples[generation & 1][i], __ATOMIC_RELAXED);
        __atomic_thread_fence(__ATOMIC_ACQUIRE);
    } while (__atomic_load_n(&input->generation, __ATOMIC_RELAXED) != generation);
    memcpy(pad, words, sizeof(*pad));
    return words[3];
}

static inline int black_input_read(const BlackInput *input, BlackPad *pad) {
    return (black_input_state(input, pad) & BLACK_CONNECTED) != 0;
}
