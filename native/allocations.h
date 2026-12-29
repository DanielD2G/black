#pragma once
#include <stdlib.h>

#ifdef BLACK_SAMPLE_MALLOC
extern unsigned char black_sampling;
void black_malloc_report(int force);
void black_sample(void *ptr, size_t bytes, int rust);
void black_forget(void *ptr);
void *black_resize(void *ptr, size_t bytes);

static inline void *sample_malloc(size_t size) {
    void *p = malloc(size);
    if (__builtin_expect(black_sampling, 0))
        black_sample(p, size, 0);
    return p;
}

static inline void *sample_calloc(size_t n, size_t size) {
    void *p = calloc(n, size);
    if (__builtin_expect(black_sampling, 0))
        black_sample(p, n * size, 0);
    return p;
}

static inline void sample_free(void *p) {
    if (__builtin_expect(black_sampling, 0))
        black_forget(p);
    free(p);
}

static inline void *sample_realloc(void *p, size_t size) {
    return __builtin_expect(black_sampling, 0) ? black_resize(p, size) : realloc(p, size);
}

static inline int sample_aligned(void **ptr, size_t align, size_t size) {
    int result = posix_memalign(ptr, align, size);
    if (__builtin_expect(black_sampling, 0) && !result)
        black_sample(*ptr, size, 0);
    return result;
}

#define posix_memalign sample_aligned
#define malloc sample_malloc
#define calloc sample_calloc
#define free sample_free
#define realloc sample_realloc
#endif
