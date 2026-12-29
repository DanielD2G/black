#include <stddef.h>
#include <stdint.h>

__declspec(dllimport) int __stdio_common_vsprintf(uint64_t, char *, size_t, const char *, void *, const void *);

#ifndef ITERATIONS
#define ITERATIONS 256
#endif

uint64_t entry(void) {
    static const char *const a[] = {"HILLS", "game", "input", "ready"};
    static const char fmt[] = "[%5s] %s (%s): %.4s";
    static const char expected[] = "[HILLS] game (input): read";
    char out[64];
    for (unsigned i = 0; i < ITERATIONS; ++i) {
        if (__stdio_common_vsprintf(0, out, sizeof(out), fmt, NULL, a) != sizeof(expected) - 1)
            return 1;
        for (size_t j = 0; j < sizeof(expected); ++j)
            if (out[j] != expected[j])
                return 2;
    }
    return 0x54585434;
}
