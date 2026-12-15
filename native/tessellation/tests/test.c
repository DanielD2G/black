#include "black_tess.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #x); exit(1); } } while (0)

struct shader {
    unsigned char *data;
    size_t size;
    uint32_t stage;
    uint32_t *code;
    size_t bytes;
};

static struct shader load(const char *path, uint32_t stage) {
    FILE *f = fopen(path, "rb");
    CHECK(f && !fseek(f, 0, SEEK_END));
    long len = ftell(f);
    CHECK(len > 0 && !fseek(f, 0, SEEK_SET));
    struct shader s = {.size = (size_t)len, .stage = stage};
    s.data = malloc(s.size);
    CHECK(s.data && fread(s.data, 1, s.size, f) == s.size);
    CHECK(!fclose(f));
    return s;
}

static uint64_t now_ns(void) {
    struct timespec t;
    CHECK(!clock_gettime(CLOCK_MONOTONIC, &t));
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

static int compare(const void *a, const void *b) {
    uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
    return (x > y) - (x < y);
}

static void repeat(const struct shader *s, unsigned count, uint64_t *samples) {
    for (unsigned i = 0; i < count; ++i) {
        uint32_t *words;
        size_t bytes;
        uint64_t t = now_ns();
        CHECK(!black_tess_compile(s->data, s->size, s->stage, &words, &bytes));
        if (samples) samples[i] = now_ns() - t;
        CHECK(words && bytes == s->bytes && !memcmp(s->code, words, bytes));
        black_tess_free(words);
    }
}

static void *worker(void *arg) {
    repeat(arg, 128, NULL);
    return NULL;
}

static void reject(const void *data, size_t n, unsigned stage, int expected) {
    uint32_t dummy, *words = &dummy;
    size_t bytes = 7;
    int status = black_tess_compile(data, n, stage, &words, &bytes);
    if (status != expected) fprintf(stderr, "stage=%u status=%d want=%d\n", stage, status, expected);
    CHECK(status == expected && !words && !bytes);
}

static void check_args(struct shader s) {
    reject(NULL, s.size, s.stage, BLACK_TESS_ARGUMENT);
    reject(s.data, s.size, 0, BLACK_TESS_STAGE);
    reject(s.data, s.size, 7 - s.stage, BLACK_TESS_STAGE);
    CHECK(black_tess_compile(s.data, s.size, s.stage, NULL, NULL) == BLACK_TESS_ARGUMENT);
    for (size_t i = 0; i < s.size; ++i)
        reject(s.data, i, s.stage, BLACK_TESS_CONTAINER);
    unsigned char *unaligned = malloc(s.size + 1);
    CHECK(unaligned);
    memcpy(unaligned + 1, s.data, s.size);
    s.data = unaligned + 1;
    repeat(&s, 1, NULL);
    memset(s.data + 32, 255, 4);
    reject(s.data, s.size, s.stage, BLACK_TESS_CONTAINER);
    free(unaligned);
    black_tess_free(NULL);
}

int main(int argc, char **argv) {
    CHECK(argc == 5);
    unsigned stage = (unsigned)atoi(argv[2]);
    struct shader s = load(argv[1], stage);
    int count = atoi(argv[4]);
    if (count < 0) {
        reject(s.data, s.size, stage, count);
        printf("%s rejection=%d\n", argv[1], count);
        free(s.data);
        return 0;
    }
    CHECK(count > 0 && count <= 100000);
    uint64_t t = now_ns();
    int rc = black_tess_compile(s.data, s.size, stage, &s.code, &s.bytes);
    uint64_t first = now_ns() - t;
    if (rc) fprintf(stderr, "compile failed, status=%d\n", rc);
    CHECK(!rc && s.code && s.bytes >= 20 && !(s.bytes % 4));
    CHECK(s.code[0] == 0x07230203 && s.code[1] == 0x00010300);
    FILE *out = fopen(argv[3], "wb");
    CHECK(out && fwrite(s.code, 1, s.bytes, out) == s.bytes && !fclose(out));
    check_args(s);
    repeat(&s, 32, NULL);
    uint64_t *times = calloc(count, sizeof(*times));
    CHECK(times);
    repeat(&s, count, times);
    qsort(times, count, sizeof(*times), compare);
    pthread_t threads[4];
    for (unsigned i = 0; i < 4; ++i) CHECK(!pthread_create(&threads[i], NULL, worker, &s));
    for (unsigned i = 0; i < 4; ++i) CHECK(!pthread_join(threads[i], NULL));
    printf("%s input=%zu output=%zu first_us=%.3f n=%d p50_us=%.3f p95_us=%.3f parallel=4x128 ok\n",
           argv[1], s.size, s.bytes, first / 1e3, count, times[count / 2] / 1e3, times[count * 95 / 100] / 1e3);
    free(times);
    black_tess_free(s.code);
    free(s.data);
    return 0;
}
