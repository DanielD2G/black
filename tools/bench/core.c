// Freestanding kernels shared by the MinGW PE and the ARM64 host library.
// One invocation always starts from the same state, including after warmup.
#include <stdint.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <emmintrin.h>
#define EXPORT __declspec(dllexport)
#else
#include <arm_neon.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#define EXPORT __attribute__((visibility("default")))
#endif

#define NOINLINE __attribute__((noinline))
typedef uint32_t u32;
typedef uint64_t u64;
typedef float vec __attribute__((ext_vector_type(4)));
EXPORT volatile u64 bench_count;

static inline u32 rot(u32 x, unsigned bits) {
    return (x << bits) | (x >> (32 - bits));
}

static inline u32 next(u32 x) {
    x ^= x << 13;
    x ^= x >> 17;
    return x ^ (x << 5);
}

static u64 digest(const void *data, u32 bytes) {
    const unsigned char *p = data;
    u64 h = 14695981039346656037ULL;
    for (u32 i = 0; i < bytes; ++i)
        h = (h ^ p[i]) * 1099511628211ULL;
    return h;
}

EXPORT u64 integers(void) {
    u32 table[256], x = 7, y = 13;
    for (u32 i = 0; i < 256; ++i)
        table[i] = x = next(x);
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        u32 t = table[x & 255];
        if (t & 4)
            x = rot(x + t, 7) ^ y;
        else if (t & 8)
            x = (y ^ t) * 0x9e3779b1;
        else
            x += rot(y, 13) + t;
        table[y & 255] ^= x;
        y = rot(y, 3) + i;
    }
    return ((u64)x << 32) | y;
}

static u32 words[16384];

static void seed(void) {
    u32 x = 11;
    for (u32 i = 0; i < 16384; ++i)
        words[i] = x = next(x);
}

// A sequential iteration modifies 64 words. A random one modifies one.
EXPORT u64 sequential(void) {
    seed();
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        u32 *p = words + (i & 255) * 64;
        for (u32 j = 0; j < 64; ++j)
            p[j] = (p[j] + i) ^ 0x9e3779b1;
    }
    return digest(words, sizeof words);
}

EXPORT u64 scattered(void) {
    seed();
    u32 x = 19;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        x = next(x);
        words[x & 16383] += x ^ i;
    }
    return digest(words, sizeof words);
}

static unsigned char src[4096], dst[4096];

EXPORT u64 rep_copy_fill(void) {
    u32 h = 17;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
#ifdef _WIN32
        unsigned char *d = src;
        const unsigned char *s = src;
        u64 size = sizeof src;
        __asm__ volatile("rep stosb" : "+D"(d), "+c"(size) : "a"(h) : "memory");
        d = dst;
        size = sizeof dst;
        __asm__ volatile("rep movsb" : "+D"(d), "+S"(s), "+c"(size) : : "memory");
#else
        memset(src, h, sizeof src);
        __asm__ volatile("" : : "r"(src) : "memory");
        memcpy(dst, src, sizeof dst);
        __asm__ volatile("" : : "r"(dst) : "memory");
#endif
        h = rot(h, 7) ^ dst[i & 4095] ^ i;
    }
    return digest(dst, sizeof dst) ^ h;
}

typedef u32 (*operation)(u32);
static NOINLINE u32 add(u32 x) { return rot(x + 0x98765431, 7); }
static NOINLINE u32 mix(u32 x) { return next(x); }
static NOINLINE u32 mul(u32 x) { return x * 0x9e3779b1; }
static NOINLINE u32 flip(u32 x) { return ~rot(x, 11); }
static operation const ops[] = {add, mix, mul, flip};

struct object { operation const *vtable; u32 salt; };

static NOINLINE u32 descend(const struct object *obj, u32 x, u32 depth) {
    if (!depth)
        return obj->vtable[x & 3](x) ^ obj->salt;
    u32 y = descend(obj, x + obj->salt, depth - 1);
    return rot(y, 3) ^ x;
}

EXPORT u64 calls(void) {
    struct object obj = {ops, 5};
    u32 x = 43;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        obj.salt = i + 1;
        x = descend(&obj, x, 16);
    }
    return x;
}

EXPORT u64 indirect_switch(void) {
    u32 x = 23, y = 41;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        x = ops[x & 3](x + i);
        switch ((x >> 8) & 7) {
        case 0: y ^= x; break;
        case 1: y += rot(x, 5); break;
        case 2: y = rot(y, 7) - x; break;
        case 3: y = (x + y) * 13; break;
        case 4: y *= x | 1; break;
        case 5: y = next(y); break;
        case 6: y -= rot(x, 9); break;
        default: y = ~y + x; break;
        }
    }
    return ((u64)x << 32) | y;
}

static NOINLINE void product(const vec *a, const vec *b, vec *out) {
    for (int j = 0; j < 4; ++j)
        out[j] = a[j].x * b[0] + a[j].y * b[1] + a[j].z * b[2] + a[j].w * b[3];
}

EXPORT u64 matrix4(void) {
    vec a[4] = {{1,2,3,4}, {5,6,7,8}, {9,10,11,12}, {13,14,15,16}};
    vec b[4] = {{1,2,0,4}, {5,1,7,0}, {0,10,1,12}, {13,0,15,1}};
    vec out[4], sum = {0};
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        a[i & 3].w = (float)(i & 255);
        product(a, b, out);
        sum += out[i & 3];
    }
    return digest(&sum, sizeof sum) ^ digest(out, sizeof out);
}

EXPORT u64 normalize3(void) {
    float x = 1, y = 2, z = 3, sum = 0;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        float inv = 1.0f / __builtin_sqrtf(x*x + y*y + z*z);
        x = x * inv + 0.25f;
        y = y * inv + (float)(i & 7);
        z = z * inv + x;
        sum += z;
    }
    float out[] = {x, y, z, sum};
    return digest(out, sizeof out);
}

// Mix two channels in groups of eight, truncate and saturate into a ring.
EXPORT u64 audio(void) {
    vec a[32], b[32];
    int16_t out[128];
    u32 h = 37;
    for (u32 i = 0; i < 32; ++i) {
        a[i] = (vec){1, -2, 3, -4} * (float)i;
        b[i] = (vec){-4, 3, -2, 1} * (float)(32 - i);
    }
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        u32 j = (i & 15) * 2;
        float gain = (float)(i & 511);
        vec l = a[j] * gain + b[j] * 128.0f;
        vec r = a[j+1] * gain + b[j+1] * 128.0f;
#ifdef _WIN32
        __m128i pcm = _mm_packs_epi32(_mm_cvttps_epi32(l), _mm_cvttps_epi32(r));
        _mm_storeu_si128((__m128i *)(out + j*4), pcm);
#else
        vst1q_s16(out + j*4, vcombine_s16(vqmovn_s32(vcvtq_s32_f32(l)),
                                        vqmovn_s32(vcvtq_s32_f32(r))));
#endif
        __asm__ volatile("" : : "r"(out) : "memory");
        h = rot(h, 5) ^ (u32)out[j*4 + ((i >> 4) & 7)];
    }
    return digest(out, sizeof out) ^ h;
}

EXPORT u64 strings(void) {
    static const char *const paths[] = {
        "Data/Actors/hero_03.mesh", "FX/Env/lights_001.dds", "sound/UI/master.bank",
        "Core/Textures/stone_D.png", "config.ini", "cache/levels/entry_18.bin",
        "data/Effects/cloud_2.dds", "Text/English/strings.txt"
    };
    u32 h = 2166136261u;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        const char *p = paths[(h + i) & 7];
        while (*p) {
            u32 c = (unsigned char)*p++;
            if (c >= 'A' && c <= 'Z')
                c += 'a' - 'A';
            h = (h ^ c) * 16777619u;
        }
    }
    return h;
}

#ifndef _WIN32
// Bionic annotates pthread_self as const. Keep one lookup per iteration.
static pthread_t (*volatile current_thread)(void) = pthread_self;
#endif

EXPORT u64 imports(void) {
    u32 h = 17;
#ifdef _WIN32
    DWORD key = TlsAlloc(), tid = GetCurrentThreadId();
    HANDLE heap = GetProcessHeap();
    CRITICAL_SECTION lock;
    InitializeCriticalSection(&lock);
    if (key == TLS_OUT_OF_INDEXES || !TlsSetValue(key, &h)) return 0;
#else
    pthread_key_t key;
    pthread_t tid = current_thread();
    pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    if (pthread_key_create(&key, NULL) || pthread_setspecific(key, &h)) return 0;
#endif
    for (u32 i = 0, n = bench_count; i < n; ++i) {
#ifdef _WIN32
        if (TlsGetValue(key) != &h) return 0;
        EnterCriticalSection(&lock);
        LeaveCriticalSection(&lock);
        LARGE_INTEGER t;
        if (!QueryPerformanceCounter(&t) || t.QuadPart < 0) return 0;
        u32 *p = HeapAlloc(heap, 0, 64);
#else
        if (pthread_getspecific(key) != &h) return 0;
        if (pthread_mutex_lock(&lock) || pthread_mutex_unlock(&lock)) return 0;
        struct timespec t;
        if (clock_gettime(CLOCK_MONOTONIC, &t) || t.tv_sec < 0) return 0;
        u32 *p = malloc(64);
#endif
        if (!p) return 0;
        *p = i;
        __asm__ volatile("" : : "r"(p) : "memory");
        h = next(h ^ *p);
#ifdef _WIN32
        if (!HeapFree(heap, 0, p) || GetCurrentThreadId() != tid) return 0;
#else
        free(p);
        if (current_thread() != tid) return 0;
#endif
    }
#ifdef _WIN32
    DeleteCriticalSection(&lock);
    TlsFree(key);
#else
    pthread_mutex_destroy(&lock);
    pthread_key_delete(key);
#endif
    return h;
}

// Force real library calls on both targets, including fixed-size copies.
// The PE imports use the IAT directly, without a MinGW forwarding stub.
#ifdef _WIN32
#define IMPORT __declspec(dllimport)
#else
#define IMPORT
#endif
IMPORT double sin(double), cos(double), atan2(double, double);
IMPORT double exp(double), log(double), pow(double, double);
#ifdef _WIN32
extern void *(*__imp_memcpy)(void *, const void *, size_t);
extern void *(*__imp_memset)(void *, int, size_t);
#define copy_bytes __imp_memcpy
#define set_bytes __imp_memset
#else
// The system headers may lower even a freestanding call to a single
// vector store. Measure actual imported functions on both sides.
static void *(*volatile copy_bytes)(void *, const void *, size_t) = memcpy;
static void *(*volatile set_bytes)(void *, int, size_t) = memset;
#endif

#define MEMORY_CASES(N) \
EXPORT u64 copy_##N(void) { \
    for (u32 j = 0; j < N; ++j) src[j] = j * 13; \
    for (u32 i = 0, n = bench_count; i < n; ++i) { \
        src[i & (N - 1)] = i >> 3; \
        copy_bytes(dst, src, N); \
        __asm__ volatile("" : : "r"(dst) : "memory"); \
    } \
    return digest(dst, N); \
} \
EXPORT u64 fill_##N(void) { \
    for (u32 i = 0, n = bench_count; i < n; ++i) { \
        set_bytes(dst, i, N); \
        __asm__ volatile("" : : "r"(dst) : "memory"); \
    } \
    return digest(dst, N); \
}
MEMORY_CASES(16)
MEMORY_CASES(256)
MEMORY_CASES(4096)

EXPORT u64 heap(void) {
#ifdef _WIN32
    HANDLE h = GetProcessHeap();
#endif
    u32 sum = 0;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
#ifdef _WIN32
        u32 *p = HeapAlloc(h, 0, 64);
#else
        u32 *p = malloc(64);
#endif
        if (!p) return 0;
        p[15] = i;
        __asm__ volatile("" : : "r"(p) : "memory");
        sum += p[15];
#ifdef _WIN32
        if (!HeapFree(h, 0, p)) return 0;
#else
        free(p);
#endif
    }
    return sum;
}

EXPORT u64 critical(void) {
#ifdef _WIN32
    CRITICAL_SECTION lock;
    InitializeCriticalSection(&lock);
#else
    pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
#endif
    volatile u32 sum = 0;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
#ifdef _WIN32
        EnterCriticalSection(&lock);
        sum += i;
        LeaveCriticalSection(&lock);
#else
        if (pthread_mutex_lock(&lock)) return 0;
        sum += i;
        if (pthread_mutex_unlock(&lock)) return 0;
#endif
    }
#ifdef _WIN32
    DeleteCriticalSection(&lock);
#else
    pthread_mutex_destroy(&lock);
#endif
    return sum;
}

EXPORT u64 math_calls(void) {
    double sum = 0;
    for (u32 i = 0, n = bench_count; i < n; ++i) {
        double x = (double)((i & 255) + 1) / 256.0;
        double a = sin(x), b = cos(x);
        sum += atan2(a, b) + log(exp(x)) + pow(x, 1.25);
    }
    // Keep the validation stable across host libm implementations.
    return (u64)(sum * 1048576.0);
}
