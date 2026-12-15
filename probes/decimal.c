#include <stddef.h>
#include <stdint.h>

__declspec(dllimport) double strtod(const char *, char **);
__declspec(dllimport) float strtof(const char *, char **);
__declspec(dllimport) double atof(const char *);
__declspec(dllimport) double wcstod(const wchar_t *, wchar_t **);
__declspec(dllimport) float wcstof(const wchar_t *, wchar_t **);
__declspec(dllimport) double _wtof(const wchar_t *);
__declspec(dllimport) int *_errno(void);
__declspec(dllimport) char *_ecvt(double, int, int *, int *);
__declspec(dllimport) int _fcvt_s(char *, size_t, double, int, int *, int *);

#ifndef ITERATIONS
#define ITERATIONS 512
#endif

uint64_t entry(void) {
    char *end;
    wchar_t *wend;
    int *error = _errno();
    *error = 19;
    const char *number = "\t-1.25e+2,42";
    const char *half = "1.000000059604644775390626f";
    for (unsigned i = 0; i < ITERATIONS; i++) {
        if (strtod(number, &end) != -125.0 || end != number + 9) return 1;
        if (strtof(half, &end) != 0x1.000002p0f || end != half + 26) return 2;
        if (atof(end - 1) != 6.0 || _wtof(L"  .25f") != 0.25) return 3;
        if (wcstod(L"0x1.8p+2;", &wend) != 6.0 || *wend != L';') return 4;
        if (wcstof(L"-16e+!", &wend) != -16.0f || *wend != L'e') return 5;
    }
    const char *invalid = " -.";
    if (strtod(invalid, &end) != 0 || end != invalid || *error != 19) return 6;
    union { double d; uint64_t u; } value = {strtod("-1e400", NULL)};
    if (value.u != UINT64_C(0xfff0000000000000) || *error != 34) return 7;
    *error = 0;
    union { float f; uint32_t u; } tiny = {strtof("-1e-100", NULL)};
    if (tiny.u != 0x80000000u || *error != 34) return 8;
    int point, sign;
    const char *digits = _ecvt(-1.25, 2, &point, &sign);
    if (!digits || point != 1 || sign != 1 || digits[0] != '1' || digits[1] != '3' || digits[2]) return 9;
    char fixed[16];
    if (_fcvt_s(fixed, sizeof(fixed), 9.999, 2, &point, &sign) || point != 2 || sign ||
        fixed[0] != '1' || fixed[1] != '0' || fixed[2] != '0' || fixed[3] != '0' || fixed[4]) return 10;
    return 0x44454331;
}
