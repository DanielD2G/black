#include <stdint.h>
#include <string.h>
#include <locale.h>

#ifndef ITERATIONS
#define ITERATIONS 1
#endif

static char left[260];
static char right[260];

uint64_t entry(void) {
    if (!setlocale(LC_COLLATE, "C")) return 1;
    if (strcoll("Z", "a") >= 0 || strcoll("\x80", "\x7f") <= 0 ||
        strcoll("", "a") >= 0 || strcoll("a", "") <= 0 ||
        strcoll("a\0b", "a\0c") || strcoll("", "")) return 2;
    for (unsigned i = 0; i < 256; ++i) left[i + 1] = right[i + 2] = (char)(1 + i % 255);
    for (unsigned r = 0; r < ITERATIONS; ++r) {
        for (unsigned k = 0; k < 256; ++k) {
            char *a = left + 1, *b = right + 2;
            char saved = b[k];
            b[k] = 0;
            if (strcoll(a, b) <= 0 || strcoll(b, a) >= 0) return 3;
            if (strncmp(a, b, k) || strncmp(a, b, k + 1) <= 0) return 4;
            b[k] = saved;
            if (strcoll(a, b) || strcmp(a, b)) return 5;
        }
    }
    return 0x434f4c4c;
}
