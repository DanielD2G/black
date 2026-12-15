#include <stddef.h>
#include <stdint.h>

#ifndef ITERATIONS
#define ITERATIONS 32
#endif

__declspec(dllimport) int __stdio_common_vsprintf(uint64_t, char *, size_t, const char *, void *, const void *);
__declspec(dllimport) int __stdio_common_vswprintf(uint64_t, wchar_t *, size_t, const wchar_t *, void *, const void *);

uint64_t entry(void) {
    static const double values[] = {123.0, 1.25e-5, 1.0e6, 0.625, -0.0, 9.9999, 0.0001};
    static const char expected[] = "123 1.25e-05 1E+06 +000.625 -0.00 10.0 0.0001";
    char result[128];
    const char *fmt = "%g %.4g %.2G %+08.3f %.2f %#.3g %lg";
    for (unsigned i = 0; i < ITERATIONS; i++) {
        int n = __stdio_common_vsprintf(0x20, result, sizeof(result), fmt, NULL, values);
        if (n != (int)sizeof(expected) - 1) return 1;
        for (size_t j = 0; j < sizeof(expected); j++)
            if (result[j] != expected[j]) return 0x10000 | j;
    }
    wchar_t wide[32];
    static const wchar_t scientific[] = L"1.23E+002 1e-005";
    if (__stdio_common_vswprintf(0x30, wide, 32, L"%.2E %.0e", NULL, values) != 16) return 2;
    for (size_t i = 0; i < sizeof(scientific) / sizeof(*scientific); i++)
        if (wide[i] != scientific[i]) return 0x20000 | i;
    return 0x43525447;
}
