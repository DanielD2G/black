#include <stdint.h>

#define DLL __declspec(dllimport)
DLL double ldexp(double, int), scalbn(double, int), _scalb(double, long);
DLL float scalbnf(float, int);
DLL double frexp(double, int *), modf(double, double *), fmod(double, double);
DLL float modff(float, float *), fmodf(float, float);
DLL long lround(double), lroundf(float);
DLL long long llround(double), llroundf(float);
DLL double erf(double), nextafter(double, double), lgamma(double);
DLL float erff(float), nextafterf(float, float), lgammaf(float);
DLL double log1p(double), expm1(double);
DLL float log1pf(float), expm1f(float);
DLL int *_errno(void);

static uint64_t bits(double x) {
    union { double d; uint64_t u; } value = {x};
    return value.u;
}

uint64_t entry(void) {
    // Build with -DLDEXP_ONLY to measure a single hot IAT call site.
#ifdef LDEXP_ONLY
    const int repeats = 1024;
#else
    const int repeats = 4;
#endif
    for (int i = 0; i < 126 * repeats; ++i) {
        int n = (i & 127) - 64;
        if (bits(ldexp(-1.5, n)) != (UINT64_C(0xbff8000000000000) + ((uint64_t)n << 52)))
            return 1;
    }
#ifndef LDEXP_ONLY
    for (int i = 0; i < 128; ++i) {
        int n = 0;
        double whole;
        float wholef;
        if (frexp(-12., &n) != -0.75 || n != 4) return 2;
        if (scalbn(0.75, n) != 12. || _scalb(-12., -4) != -0.75 ||
            scalbnf(-1.5f, -3) != -0.1875f) return 3;
        if (modf(-8.25, &whole) != -0.25 || whole != -8. ||
            bits(modff(-3.f, &wholef)) != bits(-0.) || wholef != -3.f) return 4;
        if (bits(fmod(-6., 3.)) != bits(-0.) || fmodf(-7.f, 3.f) != -1.f) return 5;
        if (lround(-2.5) != -3 || lroundf(2.5f) != 3 ||
            llround(4294967296.5) != 4294967297LL || llroundf(-1.5f) != -2) return 6;
        if (bits(nextafter(1., 2.)) != bits(1.) + 1 ||
            nextafterf(1.f, 0.f) != 0x1.fffffep-1f) return 7;
        if (erf(0.) != 0. || erff(0.f) != 0.f || lgamma(1.) != 0. || lgammaf(2.f) != 0.f ||
            bits(log1p(-0.)) != bits(-0.) || log1pf(0.f) != 0.f ||
            bits(expm1(-0.)) != bits(-0.) || expm1f(0.f) != 0.f) return 8;
    }
    int *err = _errno();
    *err = 7;
    for (int i = 0; i < 16; ++i) {
        int n = i < 14 ? -3 : i == 14 ? -1074 : -1075;
        uint64_t want = i < 14 ? bits(-0.125) : bits(-0.) + (i == 14);
        if (bits(ldexp(-1., n)) != want || *err != (i == 15 ? 34 : 7)) return 9;
    }
#endif
    return 0x4d415448;
}
