#pragma once
#include "../native/frame_types.h"
#include <string.h>

// One writer (the activity under its lock), any number of read-only mappings.
// Publish the inactive copy last so readers never wait on a paused writer.
typedef struct {
    uint32_t generation;
    uint32_t samples[2][4];
} BlackInput;

static inline void black_input_write(BlackInput *input, int connected, const BlackPad *pad) {
    uint32_t next = __atomic_load_n(&input->generation, __ATOMIC_RELAXED) + 1;
    uint32_t words[4] = {0, 0, 0, (uint32_t)(connected != 0)};
    if (connected)
        memcpy(words, pad, sizeof(*pad));
    // A reader that observes a reused cell must also observe the prior generation.
    __atomic_thread_fence(__ATOMIC_RELEASE);
    for (unsigned i = 0; i < 4; ++i)
        __atomic_store_n(&input->samples[next & 1][i], words[i], __ATOMIC_RELAXED);
    __atomic_store_n(&input->generation, next, __ATOMIC_RELEASE);
}

static inline int black_input_read(const BlackInput *input, BlackPad *pad) {
    uint32_t words[4], generation;
    do {
        generation = __atomic_load_n(&input->generation, __ATOMIC_ACQUIRE);
        for (unsigned i = 0; i < 4; ++i)
            words[i] = __atomic_load_n(&input->samples[generation & 1][i], __ATOMIC_RELAXED);
        __atomic_thread_fence(__ATOMIC_ACQUIRE);
    } while (__atomic_load_n(&input->generation, __ATOMIC_RELAXED) != generation);
    memcpy(pad, words, sizeof(*pad));
    return words[3] != 0;
}
