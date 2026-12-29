#pragma once
#include <stdint.h>

// Standalone Vulkan tests compile the same backend without the Rust runtime.
// Strong references in Black also pull the recorder out of a static archive.
#ifdef BLACK_RUST_PROFILER
extern void black_profiler_event(uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t);
extern int black_delivery_enabled(void);
extern void black_delivery_open(uint64_t, uint64_t, uint64_t, uint64_t);
extern void black_delivery_submit(uint64_t, uint64_t, uint64_t);
#else
static inline int black_delivery_enabled(void) { return 0; }
static inline void black_profiler_event(uint64_t kind, uint64_t call, uint64_t item, uint64_t a,
                                        uint64_t b, uint64_t c) {
    (void)kind; (void)call; (void)item; (void)a; (void)b; (void)c;
}
static inline void black_delivery_open(uint64_t batch, uint64_t frame, uint64_t attempt, uint64_t begin) {
    (void)batch; (void)frame; (void)attempt; (void)begin;
}
static inline void black_delivery_submit(uint64_t batch, uint64_t frame, uint64_t queued) {
    (void)batch; (void)frame; (void)queued;
}
#endif
