#include <stdint.h>
#include <stddef.h>
typedef unsigned char BYTE;

// Force indirect calls via the IAT, avoiding linker-generated jump thunks.
#define DLL __declspec(dllimport)
DLL void *memset(void *, int, size_t), *memcpy(void *, const void *, size_t);
DLL void *memmove(void *, const void *, size_t), *memchr(const void *, int, size_t);
DLL int memcmp(const void *, const void *, size_t), strcmp(const char *, const char *);
DLL int strncmp(const char *, const char *, size_t);
DLL char *strchr(const char *, int);
DLL size_t strlen(const char *), wcslen(const wchar_t *);
DLL void *calloc(size_t, size_t), *realloc(void *, size_t);
DLL void free(void *);
DLL void *_aligned_offset_malloc(size_t, size_t, size_t);
DLL void *_aligned_offset_recalloc(void *, size_t, size_t, size_t, size_t);
DLL size_t _aligned_msize(void *, size_t, size_t);
DLL void _aligned_free(void *);
DLL float sinf(float), cosf(float), powf(float, float), sqrtf(float);
DLL double sin(double), cos(double), tan(double), atan2(double, double);
DLL double sqrt(double), exp(double), log(double), pow(double, double);
DLL double floor(double), ceil(double), fmod(double, double);

static uint64_t bits(double v) {
    union { double d; uint64_t u; } x = {v};
    return x.u;
}

uint64_t entry(void) {
    const char *s = "abc\200z";
    BYTE a[128], b[128];
    for (int i = 0; i < 256; ++i) {
        if (memset(a, i, sizeof(a)) != a || memcpy(b, a, sizeof(b)) != b ||
            memcmp(a, b, sizeof(a))) return 1;
        if (memcpy(a + 3, s, 6) != a + 3 || memmove(a + 4, a + 3, 6) != a + 4 ||
            memcmp(a + 4, s, 6) || memmove(a, a + 4, 6) != a) return 2;
        if (strlen((char *)a) != 5 || wcslen(L"\x0100\x00ffz") != 3 ||
            strchr(s, 0) != s + 5 || strchr(s, 'z') != s + 4 || strchr(s, 'y') ||
            memchr(a, -128, 5) != a + 3 || memchr(a, 128, 3)) return 3;
        if (strcmp((char *)a, s) || strcmp(s, "abc\177z") <= 0 ||
            strncmp(s, "abc\377", 4) >= 0 || strncmp(s, "abc", 3)) return 4;
        BYTE *p = calloc(8, 13);
        if (!p || p[0] || p[103]) return 5;
        p[103] = i;
        p = realloc(p, 200);
        if (!p || p[103] != i) return 6;
        free(p);
        if (sinf(0.0f) != 0.0f || cosf(0.0f) != 1.0f || powf(2.0f, 3.0f) != 8.0f ||
            sqrtf(0.25f) != 0.5f) return 8;
        if (bits(sin(-0.0)) != bits(-0.0) || bits(tan(-0.0)) != bits(-0.0) ||
            bits(cos(0.0)) != bits(1.0) || bits(atan2(-0.0, 1.0)) != bits(-0.0) ||
            bits(exp(0.0)) != bits(1.0) || bits(log(1.0)) || bits(pow(2.0, 4.0)) != bits(16.0) ||
            bits(sqrt(2.0)) != 0x3ff6a09e667f3bcdULL || bits(floor(-2.1)) != bits(-3.0) ||
            bits(ceil(-0.1)) != bits(-0.0) || bits(fmod(-7.0, 2.0)) != bits(-1.0)) return 7;
    }
    for (int i = 1; i <= 128; ++i) {
        BYTE *p = _aligned_offset_malloc(37, 64, 3);
        if (!p || (((uintptr_t)p + 3) & 63) || _aligned_msize(p, 64, 3) != 37) return 9;
        p[0] = i;
        p[36] = 255 - i;
        p = _aligned_offset_recalloc(p, 5, 25, 128, 7);
        if (!p || (((uintptr_t)p + 7) & 127) || p[0] != i || p[36] != 255 - i ||
            p[37] || p[124] || _aligned_msize(p, 128, 7) != 125) return 10;
        _aligned_free(p);
    }
    return 0x43525431;
}
