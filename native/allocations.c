#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __APPLE__
#include <malloc/malloc.h>
#else
#include <malloc.h>
#endif

// One draw per request. A small block stands for STEP bytes in expectation
// across the sample, a large one always counts for its own size.
enum { STEP = 512 << 10, DEPTH = 12, BUCKETS = 65536 };
typedef struct Sample {
    struct Sample *next;
    void *ptr;
    size_t bytes;
    int rust, samples;
    uintptr_t pc[DEPTH];
} Sample;

unsigned char black_sampling;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static _Atomic(Sample *) live[BUCKETS];
static size_t count;
static _Thread_local int busy;

__attribute__((constructor)) static void samples_init(void) {
    const char *v = getenv("BLACK_MEMORY_STATS");
    black_sampling = v && !strcmp(v, "1");
}

static unsigned bucket(void *ptr) {
    return ((uintptr_t)ptr * UINT64_C(0x9e3779b97f4a7c15)) >> 48;
}

// A translated caller uses x29 for a guest register. The system unwinder
// can follow it as a host frame and fault inside a native import. Only read
// ascending, aligned frame records on this pthread's stack.
static uintptr_t stack_top(void) {
#ifdef __APPLE__
    return (uintptr_t)pthread_get_stackaddr_np(pthread_self());
#else
    static _Thread_local uintptr_t top;
    if (!top) {
        pthread_attr_t attr;
        void *base;
        size_t size;
        if (!pthread_getattr_np(pthread_self(), &attr)) {
            if (!pthread_attr_getstack(&attr, &base, &size))
                top = (uintptr_t)base + size;
            pthread_attr_destroy(&attr);
        }
    }
    return top;
#endif
}

static void insert(Sample *s) {
    unsigned i = bucket(s->ptr);
    pthread_mutex_lock(&lock);
    s->next = atomic_load_explicit(&live[i], memory_order_relaxed);
    atomic_store_explicit(&live[i], s, memory_order_relaxed);
    ++count;
    pthread_mutex_unlock(&lock);
}

__attribute__((noinline)) void black_sample(void *ptr, size_t bytes, int rust) {
    static _Thread_local uint64_t seed;
    if (busy || !ptr)
        return;
    if (!seed)
        seed = (uintptr_t)&seed;
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    if (bytes <= seed >> 45)
        return;
    busy = 1;
    Sample *s = calloc(1, sizeof(*s));
    if (s) {
        s->ptr = ptr;
        s->bytes = bytes;
        s->rust = rust;
        uintptr_t fp = (uintptr_t)__builtin_frame_address(0), top = stack_top();
        for (int i = 0; i < DEPTH && fp < top && top - fp >= 16 && !(fp & 15); ++i) {
            uintptr_t pair[2];
            memcpy(pair, (void *)fp, sizeof(pair));
            uintptr_t ip = pair[1] & UINT64_C(0x0000ffffffffffff);
            if (ip < 4096)
                break;
            s->pc[i] = ip - 1;
            if (pair[0] <= fp)
                break;
            fp = pair[0];
        }
        insert(s);
    }
    busy = 0;
}

// Unlink before the address can be reused by another thread. Almost all
// frees miss the bucket without taking a lock.
void *black_detach(void *ptr) {
    unsigned i = bucket(ptr);
    if (busy || !ptr || !atomic_load_explicit(&live[i], memory_order_relaxed))
        return NULL;
    busy = 1;
    pthread_mutex_lock(&lock);
    Sample *head = atomic_load_explicit(&live[i], memory_order_relaxed);
    Sample **link = &head;
    while (*link && (*link)->ptr != ptr)
        link = &(*link)->next;
    Sample *s = *link;
    if (s) {
        *link = s->next;
        atomic_store_explicit(&live[i], head, memory_order_relaxed);
        --count;
    }
    pthread_mutex_unlock(&lock);
    busy = 0;
    return s;
}

void black_forget(void *ptr) {
    Sample *old = black_detach(ptr);
    if (old)
        free(old);
}

void black_resized(void *old, void *ptr, size_t bytes, int rust) {
    if (!ptr && bytes) {
        if (old)
            insert(old);
        return;
    }
    free(old);
    black_sample(ptr, bytes, rust);
}

void *black_resize(void *ptr, size_t bytes) {
    Sample *old = black_detach(ptr);
    void *p = realloc(ptr, bytes);
    black_resized(old, p, bytes, 0);
    return p;
}

static int by_stack(const void *a, const void *b) {
    const Sample *x = a, *y = b;
    if (x->rust != y->rust)
        return x->rust - y->rust;
    if (x->bytes >> 20 != y->bytes >> 20)
        return x->bytes < y->bytes ? -1 : 1;
    return memcmp(x->pc, y->pc, sizeof(x->pc));
}

static int largest(const void *a, const void *b) {
    const Sample *x = a, *y = b;
    return x->bytes < y->bytes ? 1 : x->bytes > y->bytes ? -1 : 0;
}

static void print_stack(const Sample *s, uintptr_t base) {
    char line[512];
    int n = snprintf(line, sizeof(line), "compat malloc_stack %s %zu %d", s->rust ? "rust" : "native", s->bytes, s->samples);
    for (int i = 0; i < DEPTH && s->pc[i]; ++i) {
        Dl_info info;
        if (!dladdr((void *)s->pc[i], &info) || (uintptr_t)info.dli_fbase != base)
            break;
        n += snprintf(line + n, sizeof(line) - n, " %zx", s->pc[i] - base);
    }
    fprintf(stderr, "%s\n", line);
}

void black_malloc_report(int force) {
    static pthread_mutex_t printing = PTHREAD_MUTEX_INITIALIZER;
    static time_t last;
    if (!black_sampling || pthread_mutex_trylock(&printing))
        return;
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    if (!force && last && now.tv_sec - last < 10)
        goto done;
    last = now.tv_sec;
#ifdef __APPLE__
    malloc_statistics_t stats;
    malloc_zone_statistics(NULL, &stats);
    size_t heap = stats.size_in_use;
#else
    size_t heap = mallinfo().uordblks;
#endif
    pthread_mutex_lock(&lock);
    Sample *rows = calloc(count + 1, sizeof(Sample));
    size_t used = 0;
    if (rows)
        for (unsigned i = 0; i < BUCKETS; ++i)
            for (Sample *s = atomic_load_explicit(&live[i], memory_order_relaxed); s; s = s->next)
                rows[used++] = *s;
    pthread_mutex_unlock(&lock);
    if (!rows)
        goto done;
    qsort(rows, used, sizeof(*rows), by_stack);
    size_t groups = 0, total[2] = {0};
    for (size_t i = 0, end; i < used; i = end) {
        size_t sum = 0;
        end = i;
        do {
            sum += rows[end].bytes < STEP ? STEP : rows[end].bytes;
        } while (++end < used && !by_stack(&rows[i], &rows[end]));
        total[rows[i].rust] += sum;
        rows[groups] = rows[i];
        rows[groups].bytes = sum;
        rows[groups++].samples = (int)(end - i);
    }
    fprintf(stderr, "compat malloc_live rust=%zu native=%zu remainder=%lld heap=%zu samples=%zu groups=%zu\n",
            total[1], total[0], (long long)heap - (long long)total[0] - (long long)total[1], heap, used, groups);
    qsort(rows, groups, sizeof(*rows), largest);
    Dl_info info;
    if (dladdr((void *)black_malloc_report, &info))
        for (size_t i = 0; i < groups && i < 64; ++i)
            print_stack(&rows[i], (uintptr_t)info.dli_fbase);
    free(rows);
done:
    pthread_mutex_unlock(&printing);
}
